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
  app-bundle-fingerprint # last seeded desktop payload (macOS .app only)
  launcher-cutover.request
  releases/
    gen-<timestamp>-<pid>/
      agent-doctor-desktop(.exe)
      agent-doctor-cli(.exe)           # when built or bundled in resources/
      agent-doctor-mcp(.exe)           # Windows, optional
      agent-doctor-exec-host(.exe)     # optional (Phase 2+)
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

## Windows installer

`desktop/scripts/prebuild-cli.sh` and `desktop/scripts/prebuild-launcher.sh` build
`agent-doctor-cli`, `agent-doctor-launcher`, and `agent-doctor-publish` into Tauri
`resources/`. Bundled resources install to `$INSTDIR\` (Tauri `resources/` → `""`),
with `$INSTDIR\resources\` kept as a fallback. NSIS post-install runs
`agent-doctor-launcher bootstrap "$INSTDIR"`, which seeds
`releases/gen-install-*`, writes `current.json`, and replaces `Agent Doctor.exe`
with the stable launcher so shortcuts launch the watchdog.

## macOS `.app` bundle

`prebuild-launcher.sh` also runs on macOS release builds. After Tauri produces
`target/release/bundle/macos/<Product>.app`, CI runs
`desktop/scripts/wrap-macos-app-launcher.sh`:

1. Reads `CFBundleExecutable` from `Contents/Info.plist` (falls back to the sole
   `Contents/MacOS/` binary).
2. Moves the real desktop binary to
   `Contents/Resources/launcher-payload/agent-doctor-desktop`.
3. Installs `agent-doctor-launcher` at `Contents/MacOS/<CFBundleExecutable>` so
   Finder / Dock / `open -a` start the watchdog.
4. Copies `agent-doctor-publish` into `Contents/MacOS/` and `Contents/Resources/`.
5. Re-signs Mach-O binaries and the bundle: `codesign --force --deep --options runtime
   --sign "$APPLE_SIGNING_IDENTITY"` when that variable is set, otherwise ad-hoc
   `codesign --force --deep --sign -`.

The script is idempotent: re-running on the same `.app` refreshes launcher bytes
without duplicating payload work.

On first launch (no `current.json`), the launcher seeds
`~/Library/Application Support/AgentDoctor/releases/gen-bundle-*` from the bundled
payload and companions under `Contents/MacOS/` / `Contents/Resources/`, then sets
`active` and `lkg`. When the user replaces the app in `/Applications` with a newer
build, a changed payload fingerprint stages `gen-bundle-*` into `pending` (same
safe upgrade path as Windows); matching fingerprints skip re-seeding on normal
starts. Copied generation binaries are re-signed when `APPLE_SIGNING_IDENTITY` is set.

Manual bootstrap (optional): `agent-doctor-launcher bootstrap "/Applications/Agent Doctor.app"`.

## Publish without a running launcher

When `launcher.pid` is not alive, publish keeps `pending` and logs that the next
launcher start activates the build. It may spawn a detached launcher when
`AGENT_DOCTOR_LAUNCHER_BIN` or a sibling launcher binary exists.

## Graceful cutover

The launcher writes `desktop-quit.request`; managed desktop instances exit cleanly
before the launcher starts the pending generation (with a timeout, then force-kill).

## Linux

Installer entry wiring is Windows-first in Phase 1; use the launcher binary
manually or via `agent-doctor-publish` on Linux.