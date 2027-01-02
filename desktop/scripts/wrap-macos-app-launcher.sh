#!/usr/bin/env bash
# Replace the .app's CFBundleExecutable with agent-doctor-launcher and park the
# real desktop binary under Contents/Resources/launcher-payload/ (idempotent).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
DESKTOP_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
ROOT="$(cd "$DESKTOP_DIR/.." && pwd)"

APP_BUNDLE="${1:-}"
LAUNCHER_BIN="${2:-}"
PUBLISH_BIN="${3:-}"

if [[ -z "$APP_BUNDLE" || ! -d "$APP_BUNDLE/Contents" ]]; then
  echo "Usage: wrap-macos-app-launcher.sh <path-to.app> [launcher-binary] [publish-binary]" >&2
  exit 1
fi

DESKTOP_EXE_NAME="agent-doctor-desktop"
PAYLOAD_DIR="$APP_BUNDLE/Contents/Resources/launcher-payload"
PAYLOAD_DESKTOP="$PAYLOAD_DIR/$DESKTOP_EXE_NAME"
INFO_PLIST="$APP_BUNDLE/Contents/Info.plist"

if [[ ! -f "$INFO_PLIST" ]]; then
  echo "ERROR: missing Info.plist in $APP_BUNDLE" >&2
  exit 1
fi

read_bundle_executable() {
  if command -v plutil >/dev/null 2>&1; then
    plutil -extract CFBundleExecutable raw -o - "$INFO_PLIST" 2>/dev/null || true
    return
  fi
  python3 - <<'PY' "$INFO_PLIST"
import re, sys
text = open(sys.argv[1], encoding="utf-8", errors="replace").read()
m = re.search(r"<key>CFBundleExecutable</key>\s*<string>([^<]+)</string>", text)
print(m.group(1).strip() if m else "", end="")
PY
}

BUNDLE_EXE="$(read_bundle_executable)"
if [[ -z "$BUNDLE_EXE" ]]; then
  # Fall back to the sole file in MacOS/
  shopt -s nullglob
  MACOS_FILES=("$APP_BUNDLE/Contents/MacOS"/*)
  shopt -u nullglob
  if [[ ${#MACOS_FILES[@]} -eq 1 && -f "${MACOS_FILES[0]}" ]]; then
    BUNDLE_EXE="$(basename "${MACOS_FILES[0]}")"
  else
    echo "ERROR: could not resolve CFBundleExecutable" >&2
    exit 1
  fi
fi

MACOS_EXE="$APP_BUNDLE/Contents/MacOS/$BUNDLE_EXE"
WRAP_MARKER="$PAYLOAD_DIR/.wrapped-by-launcher"

RESOURCES_LAUNCHER="$APP_BUNDLE/Contents/Resources/agent-doctor-launcher"
DEFAULT_LAUNCHER="$DESKTOP_DIR/src-tauri/resources/agent-doctor-launcher"
DEFAULT_PUBLISH="$DESKTOP_DIR/src-tauri/resources/agent-doctor-publish"
LAUNCHER_BIN="${LAUNCHER_BIN:-$DEFAULT_LAUNCHER}"
PUBLISH_BIN="${PUBLISH_BIN:-$DEFAULT_PUBLISH}"

if [[ ! -f "$LAUNCHER_BIN" ]]; then
  echo "ERROR: launcher binary not found at $LAUNCHER_BIN" >&2
  exit 1
fi

is_launcher_binary() {
  local file="$1"
  [[ -f "$file" ]] || return 1
  if cmp -s "$file" "$LAUNCHER_BIN"; then
    return 0
  fi
  if [[ -f "$RESOURCES_LAUNCHER" ]] && cmp -s "$file" "$RESOURCES_LAUNCHER"; then
    return 0
  fi
  return 1
}

mkdir -p "$PAYLOAD_DIR"

PAYLOAD_LOCKED=0
if [[ -f "$PAYLOAD_DESKTOP" || -f "$WRAP_MARKER" ]]; then
  PAYLOAD_LOCKED=1
fi

if [[ "$PAYLOAD_LOCKED" -eq 0 ]]; then
  if [[ -f "$MACOS_EXE" ]] && ! is_launcher_binary "$MACOS_EXE"; then
    mv "$MACOS_EXE" "$PAYLOAD_DESKTOP"
  elif [[ ! -f "$PAYLOAD_DESKTOP" ]]; then
    echo "ERROR: no desktop binary to wrap (missing desktop at $MACOS_EXE and no payload)" >&2
    exit 1
  fi
elif [[ ! -f "$PAYLOAD_DESKTOP" ]]; then
  echo "ERROR: wrap marker present but payload desktop missing at $PAYLOAD_DESKTOP" >&2
  exit 1
fi

if is_launcher_binary "$PAYLOAD_DESKTOP"; then
  echo "ERROR: payload desktop is a launcher binary; refusing to continue" >&2
  exit 1
fi

cp -f "$LAUNCHER_BIN" "$MACOS_EXE"
chmod +x "$MACOS_EXE"
cp -f "$LAUNCHER_BIN" "$RESOURCES_LAUNCHER"
chmod +x "$RESOURCES_LAUNCHER"

if [[ -f "$PUBLISH_BIN" ]]; then
  cp -f "$PUBLISH_BIN" "$APP_BUNDLE/Contents/MacOS/agent-doctor-publish"
  chmod +x "$APP_BUNDLE/Contents/MacOS/agent-doctor-publish"
  cp -f "$PUBLISH_BIN" "$APP_BUNDLE/Contents/Resources/agent-doctor-publish"
  chmod +x "$APP_BUNDLE/Contents/Resources/agent-doctor-publish"
fi

touch "$WRAP_MARKER"

sign_path() {
  local target="$1"
  if [[ "$(uname -s)" != "Darwin" ]]; then
    return 0
  fi
  if [[ -n "${APPLE_SIGNING_IDENTITY:-}" ]]; then
    codesign --force --options runtime --sign "$APPLE_SIGNING_IDENTITY" --timestamp "$target"
  else
    codesign --force --sign - "$target"
  fi
}

if [[ "$(uname -s)" == "Darwin" ]]; then
  sign_path "$PAYLOAD_DESKTOP"
  sign_path "$MACOS_EXE"
  if [[ -f "$APP_BUNDLE/Contents/MacOS/agent-doctor-publish" ]]; then
    sign_path "$APP_BUNDLE/Contents/MacOS/agent-doctor-publish"
  fi
  for name in agent-doctor-cli agent-doctor-mcp agent-doctor-exec-host; do
    for dir in "$APP_BUNDLE/Contents/MacOS" "$APP_BUNDLE/Contents/Resources"; do
      if [[ -f "$dir/$name" ]]; then
        sign_path "$dir/$name"
      fi
    done
  done
  if [[ -n "${APPLE_SIGNING_IDENTITY:-}" ]]; then
    codesign --force --deep --options runtime --sign "$APPLE_SIGNING_IDENTITY" --timestamp "$APP_BUNDLE"
  else
    codesign --force --deep --sign - "$APP_BUNDLE"
  fi
fi

echo "Wrapped launcher entry at $MACOS_EXE (payload: $PAYLOAD_DESKTOP)"