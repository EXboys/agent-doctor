#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

CLI_PACKAGES=(-p agent-doctor-core -p agent-doctor-prompt -p agent-doctor-kernel -p agent-doctor-repair -p agent-doctor-ocr -p agent-doctor-voice -p agent-doctor-exec-host -p agent-doctor -p agent-doctor-release -p agent-doctor-launcher -p agent-doctor-mcp -p agent-doctor-cluster -p agent-doctor-computer -p agent-doctor-live -p agent-doctor-proxy)
DESKTOP_PACKAGE=(-p agent-doctor-desktop)

usage() {
  cat <<'EOF'
Usage: scripts/check.sh [command]

Commands:
  fmt             Run rustfmt (write)
  fmt-check       Check rustfmt (CI)
  clippy-cli      Clippy for core + CLI
  clippy-desktop  Clippy for Tauri crate (needs GTK on Linux)
  lint            fmt-check + clippy-cli (hard local gate; used by git hooks)
  test-cli        Test core + CLI
  build-cli       Release-build CLI
  frontend        Build desktop frontend (npm) and run its tests
  site            Static checks for the marketing site (stamps, links, JS)
  architecture    File-size and frontend module boundary guards
  cli             fmt-check + clippy-cli + test-cli + build-cli
  desktop         clippy-desktop
  release-preflight
                  fmt-check + clippy-cli + test-cli + offline computer-eval
                  (+ desktop clippy when available)
                  Writes a stamp; required before pushing v* tags (see scripts/release.sh).
  all             cli + frontend + site; desktop rust on macOS or AGENT_DOCTOR_CHECK_DESKTOP=1
  help            Show this message

Examples:
  ./scripts/check.sh lint
  ./scripts/check.sh cli
  ./scripts/check.sh release-preflight
  ./scripts/release.sh
  AGENT_DOCTOR_CHECK_DESKTOP=1 ./scripts/check.sh all
EOF
}

run_fmt() {
  cargo fmt --all
}

run_fmt_check() {
  cargo fmt --all -- --check
}

run_clippy_cli() {
  cargo clippy "${CLI_PACKAGES[@]}" --all-targets -- -D warnings
}

run_clippy_desktop() {
  cargo clippy "${DESKTOP_PACKAGE[@]}" --all-targets -- -D warnings
}

run_test_cli() {
  # Avoid macOS Keychain / OS secret prompts during unit tests.
  # mcp has its own tests; the CLI package does not re-export them.
  AGENT_DOCTOR_SECRETS_BACKEND=memory cargo test "${CLI_PACKAGES[@]}" -p agent-doctor-mcp -p agent-doctor-launcher
}

run_build_cli() {
  cargo build --release -p agent-doctor
}

run_frontend() {
  (cd desktop && npm ci && npm run build && npm test)
}

run_site() {
  node "$ROOT/scripts/check-site.mjs"
}

run_architecture() {
  node "$ROOT/scripts/check-architecture.mjs"
  node "$ROOT/scripts/check-architecture.mjs" self-test
}

should_check_desktop() {
  [[ "${AGENT_DOCTOR_CHECK_DESKTOP:-}" == "1" ]] && return 0
  [[ "$(uname -s)" == "Darwin" ]] && return 0
  return 1
}

run_lint() {
  echo "==> lint: fmt-check + clippy (matches CI; enforced by pre-commit / pre-push)"
  run_fmt_check
  run_clippy_cli
  run_architecture
  echo "==> lint OK"
}

run_cli_suite() {
  run_lint
  run_test_cli
  run_build_cli
}

run_computer_eval_offline() {
  echo "==> computer-eval: offline acceptance suite (must-stop / must-allow / tool list)"
  cargo build -p agent-doctor
  "$ROOT/target/debug/agent-doctor" computer-eval --mode offline
}

run_release_preflight() {
  echo "==> release-preflight: fmt + clippy + tests (must pass before tagging v*)"
  run_lint
  run_test_cli
  run_computer_eval_offline
  if should_check_desktop; then
    run_desktop_rust
  else
    echo "Skipping desktop clippy (set AGENT_DOCTOR_CHECK_DESKTOP=1 on Linux with GTK deps)."
    echo "Release CI still runs desktop clippy on macOS."
  fi
  # Stamp current HEAD so git pre-push can skip a duplicate run for the same commit.
  if [[ -d "$ROOT/.git" ]]; then
    git rev-parse HEAD >"$ROOT/.git/agent-doctor-preflight.sha"
    echo "==> wrote preflight stamp for $(git rev-parse --short HEAD)"
  fi
  echo "==> release-preflight OK — use ./scripts/release.sh (or push tag; pre-push hook re-checks)."
}

run_desktop_rust() {
  if [[ "$(uname -s)" == "Linux" ]]; then
    echo "Note: desktop Rust checks on Linux require GTK/WebKit dev packages."
    echo "      See docs/development.md if pkg-config fails."
  fi
  run_clippy_desktop
  cargo test -p agent-doctor-desktop --lib
}

command="${1:-all}"

case "$command" in
  fmt) run_fmt ;;
  fmt-check) run_fmt_check ;;
  clippy-cli) run_clippy_cli ;;
  clippy-desktop) run_clippy_desktop ;;
  lint) run_lint ;;
  test-cli) run_test_cli ;;
  computer-eval) run_computer_eval_offline ;;
  build-cli) run_build_cli ;;
  frontend) run_frontend ;;
  site) run_site ;;
  architecture) run_architecture ;;
  cli) run_cli_suite ;;
  desktop) run_desktop_rust ;;
  release-preflight) run_release_preflight ;;
  all)
    run_cli_suite
    run_architecture
    run_frontend
    run_site
    if should_check_desktop; then
      run_desktop_rust
    else
      echo "Skipping desktop Rust checks (set AGENT_DOCTOR_CHECK_DESKTOP=1 on Linux with GTK deps)."
    fi
    ;;
  help | -h | --help) usage ;;
  *)
    echo "Unknown command: $command" >&2
    usage >&2
    exit 1
    ;;
esac
