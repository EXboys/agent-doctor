#!/usr/bin/env bash
# Build the stable desktop launcher and copy it into Tauri resources for NSIS.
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

echo "Building agent-doctor-launcher (release)…"
cargo build --release -p agent-doctor-launcher --bin agent-doctor-launcher

if [[ "$IS_WINDOWS" -eq 1 ]]; then
  SRC="$ROOT/target/release/agent-doctor-launcher.exe"
  DEST="$RESOURCES/agent-doctor-launcher.exe"
else
  SRC="$ROOT/target/release/agent-doctor-launcher"
  DEST="$RESOURCES/agent-doctor-launcher"
fi

cp -f "$SRC" "$DEST"
chmod +x "$DEST"
echo "Installed launcher at $DEST"