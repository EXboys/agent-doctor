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

- `start_turn` — runs `PromptSessionOptions` in the host; streams `push` channel `turn` with `{ seq, payload, … }` until the final response carries `PromptSessionReport`.
- `subscribe_turn` — `after_seq` cursor replay (strictly greater than cursor) plus live events for reconnect.
- `cancel_turn`, `steer_turn`, `resolve_permission`, `list_active_turns`, `ping`, `hello`.

On host boot, any `running` / `waiting_approval` rows left from a crashed host are marked `failed` with a `host_recovered` event.

## UI behavior

- Local Ask turns go through the host (`desktop/src-tauri/src/exec_host.rs`).
- After the WebView registers `prompt-session-event` / `task-runs-changed` listeners, the frontend calls `reattach_exec_host_turns_command`: persisted events replay from SQLite, then one concurrent live subscriber per active turn.
- Cursors in `exec-host-cursors.json` advance only after an event is emitted (skipped seq values are not double-painted).
- Mid-turn steer (`steer_prompt_session_command`) goes through `steer_turn` on the host; after a UI restart the same RPC works when the task list still shows an active run.
- When the UI exits while the host still has active turns, `TaskRunRegistry` does **not** mark runs `interrupted`.

See also Phase 1 launcher notes in `docs/desktop-launcher.md` (PR #157).