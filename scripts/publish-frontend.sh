#!/usr/bin/env bash
# Stage a new L2 frontend bundle under ~/.agent-doctor/frontend-releases/ and activate it.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DESKTOP="$ROOT/desktop"

cd "$DESKTOP"
echo "==> Typecheck"
npx tsc --noEmit
echo "==> Build frontend"
npm run build

DIST="$DESKTOP/dist"
if [[ ! -f "$DIST/index.html" ]]; then
  echo "missing $DIST/index.html — build failed?" >&2
  exit 1
fi

echo "==> Validate + publish via CLI"
cd "$ROOT"
cargo run -p agent-doctor -- frontend publish --dist "$DIST"