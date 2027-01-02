#!/usr/bin/env bash
# Detached-friendly staging entrypoint for launcher-managed desktop releases.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
exec cargo run --release -p agent-doctor-launcher --bin agent-doctor-publish