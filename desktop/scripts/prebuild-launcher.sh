#!/usr/bin/env bash
# Build the stable desktop launcher (and publish helper) for bundled installers.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
DESKTOP_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
ROOT="$(cd "$DESKTOP_DIR/.." && pwd)"
RESOURCES="$DESKTOP_DIR/src-tauri/resources"

cd "$ROOT"
mkdir -p "$RESOURCES"

IS_WINDOWS=0
if [[ "${OS:-}" == "Windows_NT" || "$OSTYPE" == "msys" || "$OSTYPE" == "cygwin" ]]; then
  IS_WINDOWS=1
fi

echo "Building agent-doctor-launcher and agent-doctor-publish (release)…"
cargo build --release -p agent-doctor-launcher --bin agent-doctor-launcher --bin agent-doctor-publish

if [[ "$IS_WINDOWS" -eq 1 ]]; then
  LAUNCHER_SRC="$ROOT/target/release/agent-doctor-launcher.exe"
  LAUNCHER_DEST="$RESOURCES/agent-doctor-launcher.exe"
  PUBLISH_SRC="$ROOT/target/release/agent-doctor-publish.exe"
  PUBLISH_DEST="$RESOURCES/agent-doctor-publish.exe"
else
  LAUNCHER_SRC="$ROOT/target/release/agent-doctor-launcher"
  LAUNCHER_DEST="$RESOURCES/agent-doctor-launcher"
  PUBLISH_SRC="$ROOT/target/release/agent-doctor-publish"
  PUBLISH_DEST="$RESOURCES/agent-doctor-publish"
fi

cp -f "$LAUNCHER_SRC" "$LAUNCHER_DEST"
chmod +x "$LAUNCHER_DEST"
echo "Installed launcher at $LAUNCHER_DEST"

if [[ -f "$PUBLISH_SRC" ]]; then
  cp -f "$PUBLISH_SRC" "$PUBLISH_DEST"
  chmod +x "$PUBLISH_DEST"
  echo "Installed publish helper at $PUBLISH_DEST"
fi