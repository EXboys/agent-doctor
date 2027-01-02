# Phase 2: out-of-process execution host

The desktop UI talks to a persistent local **execution host** (`agent-doctor-exec-host`) over loopback WebSocket. Prompt turns run inside that process so a UI restart (for example Phase 1 launcher cutover) does not kill in-flight agent work.

## Discovery

Per-user files under the Agent Doctor config directory:

| File | Purpose |
|------|---------|
| `exec-host.json` | `pid`, `port` (default `18766`), `token`, `started_at_ms` |
| `exec-host-turns.db` | SQLite WAL store of turn events (`seq` monotonic per database) |
| `exec-host-cursors.json` | Last applied `seq` per `(client_run_id, turn_id)` for UI reconnect |

The desktop spawns `agent-doctor-exec-host run` detached when no live host answers (bundled next to the CLI in release builds). Development falls back to an embedded in-process host when the binary is missing.

## Protocol (summary)

Authenticated JSON-RPC over `ws://127.0.0.1:<port>/ws`:

- `start_turn` — runs the complete `PromptSessionOptions` (including `image_paths` and `think_level`) in the host; streams `push` channel `turn` with `{ seq, payload, … }` until the final response carries `PromptSessionReport`.
- `subscribe_turn` — `after_seq` cursor replay (strictly greater than cursor) plus live events for reconnect. The response `{ finished, status }` arrives only after the turn ends.
- `cancel_turn`, `steer_turn`, `resolve_permission`, `list_active_turns`, `ping`, `hello`.
- `resolve_permission` stores a `permission_resolved` event marked `answered_by_client`, so a later rebuild knows the question is closed.

On host boot, any `running` / `waiting_approval` rows left from a crashed host are marked `failed` with a `host_recovered` event.

## UI behavior

- Local Ask turns go through the host (`desktop/src-tauri/src/exec_host.rs`).
- Every stop path (chat, task list, island, Esc and other computer-use stops) goes through `PromptSessionState`, which forwards host-backed runs to `cancel_turn`. A stop sent before the host registered the turn is delivered with its first event.
- At boot, `exec_host_resume.rs` rebuilds each saved active run from its host event log. Live turns keep running and get their open questions back; turns that ended while the UI was closed get their real result. Only turns the host lost are marked `interrupted`.
- The desktop follows each live turn from startup, so the task list and island stay current without a chat window. Events for the chat page wait until it calls `reattach_exec_host_turns_command` with `ready: true` (at most 15 seconds).
- Cursors in `exec-host-cursors.json` advance only after an event is emitted (skipped seq values are not double-painted).
- Mid-turn steer (`steer_prompt_session_command`) goes through `steer_turn` on the host; after a UI restart the same RPC works when the task list still shows an active run.
- Exiting the UI leaves host-backed turns running.

See also Phase 1 launcher notes in `docs/desktop-launcher.md` (PR #157).