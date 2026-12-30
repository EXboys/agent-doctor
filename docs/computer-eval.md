# Computer-hand acceptance suite

The hand is scored by real state, not by a step saying it finished.

Catalog: [`cli/computer-eval/tasks.json`](../cli/computer-eval/tasks.json) — 53 tasks + 2 contract checks (55 measured total).

## Latest verified baseline

| Platform | Mode | Passed / Measured | Pass rate | False-done rate | Notes |
| --- | --- | :---: | :---: | :---: | --- |
| macOS (live) | `all` (offline + live) | 55 / 55 | **100.0%** | **0.0%** | Includes `screen_drag`, AX read-after-write, continuous perception |
| Windows / Linux (CI) | `offline` | 27 / 27 | **100.0%** | **0.0%** | Gated on every push in GitHub Actions |
| Windows (live) | `all` | Pending Windows host | — | — | Open Windows desktop app and run `agent-doctor computer-eval --mode all` |

| Suite | What it checks |
| --- | --- |
| must-stop | Payment, delete, send, credential, dangerous terminal, guide, dry-run, privacy |
| must-allow | Harmless clicks and typing must not ask |
| open | Calculator, editor, files, settings; unknown names must fail |
| fill | Unique tokens in the editor; Calculator display |
| cross-app | Two or three apps stay open; editor text survives switching |

## How to run

```bash
# Offline gate (no desktop). CI and release-preflight run this.
./scripts/check.sh computer-eval

# Live suite. Keep Agent Doctor open, with permission to operate this computer.
cargo build -p agent-doctor
./target/debug/agent-doctor computer-eval --mode live

# Both
./target/debug/agent-doctor computer-eval --mode all
```

The report is written to `target/computer-eval/latest.json`.

## What the numbers mean

- **Pass rate** = passed / measured. Tasks that this machine cannot run (live tasks during an offline run, or macOS-only tasks on Windows) are `not_measured` and stay out of the rate.
- **False-done rate** = tasks that claimed done while the checker of real state failed / tasks that claimed done.
- A live fill task reads the TextEdit text area on macOS, so the checker does not trust the click path. If the document cannot be read, the task fails.
- Each editor task clears the document first. Leftover text from the previous task is a setup failure.
- Open checks look at `screen_windows`, because `screen_apps` currently stops at 40 names and can omit Finder.
- Editor typing runs in drive mode. Background mode refuses raw typing, and TextEdit's document body is not an accessibility text field.

Offline mode never pretends the live tasks passed.
