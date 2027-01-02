# Desktop launcher (Phase 1)

Self-updates stage immutable generations under a per-user release root instead of
overwriting the running executable.

## Layout

| Platform | Release root |
|----------|----------------|
| Windows | `%LOCALAPPDATA%\AgentDoctor` |
| macOS | `~/Library/Application Support/AgentDoctor` |
| Linux | `$XDG_DATA_HOME/AgentDoctor` (fallback `~/.local/share/AgentDoctor`) |

```
AgentDoctor/
  current.json           # active, lkg, pending, last_failure (atomic updates)
  launcher-cutover.request
  releases/
    gen-<timestamp>-<pid>/
      agent-doctor-desktop(.exe)
      generation.json
      launcher-ready.signal   # written by the desktop on successful startup
```

## Binaries

- `agent-doctor-launcher` — user-facing entry: supervises ready handshake, stability window, rollback to LKG, and cutover requests.
- `agent-doctor-publish` — detached staging: build, smoke-test, copy into `releases/<gen-id>/`, set `pending`, signal cutover.
- `./scripts/publish-desktop.sh` — runs publish from the repo root.

## Desktop flags

- `--smoke-test` — isolated startup (temp WebView2/user data, no single-instance); exit `0` on success. On headless Linux without a display, exits `0` without opening a window.
- `--launcher-ready-signal <path>` — write `ready` to the path after `configure_app` core initialization.

## Timeouts (override for tests)

- `AGENT_DOCTOR_LAUNCHER_READY_TIMEOUT_MS` (default 10000)
- `AGENT_DOCTOR_LAUNCHER_STABILITY_MS` (default 15000)
- `AGENT_DOCTOR_RELEASE_ROOT` — override release root