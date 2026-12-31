# End-to-end agent evaluation

`agent-doctor agent-eval` measures whether an assistant can finish a job on its own. Each run gives the assistant one sentence and leaves tool choice to the model. Afterwards an independent checker inspects the final state: files written, records the website received, and data the desktop app saved.

`computer-eval` runs scripted steps to check the tools. This suite checks the model and the tools together.

## Running

```bash
cargo build -p agent-doctor

# 20 tasks, 3 runs each, 4 at a time, desktop tasks included
./target/debug/agent-doctor agent-eval --jobs 4 --desktop

./target/debug/agent-doctor agent-eval --list
./target/debug/agent-doctor agent-eval --self-check            # verify checkers, no model
./target/debug/agent-doctor agent-eval --category files --runs 1
./target/debug/agent-doctor agent-eval --only booking,restock
./target/debug/agent-doctor agent-eval --compare OLD_DIR NEW_DIR
```

| Flag | Meaning |
| --- | --- |
| `--runtime` | `doctor` (built in, default) or another runtime such as `codex` or `claude-code` |
| `--provider-id`, `--model` | Service and model. Defaults match chat and use the official free allowance |
| `--runs`, `--seed` | Runs per task (default 3) and data seed. The same seed rebuilds the same data |
| `--timeout` | Seconds per run, default 300 |
| `--jobs` | Parallel runs. Desktop tasks always run one at a time |
| `--desktop` | Include desktop tasks. Needs macOS, `swiftc`, Agent Doctor open, and background mode |
| `--price-in`, `--price-out`, `--price-cached` | Price per million tokens; cost is computed only when given |
| `--approve`, `--external-browser` | External runtimes: approve permission prompts, wire browser tools |
| `--min-success` | Exit with an error below this success percentage |

Runs spend real model quota; each counts as one chat turn, 60 for a full session. One Ctrl-C stops and keeps finished results. The session also stops when quota runs out. `agent-eval --resume <dir>` continues it and keeps passed and failed results. Use `--provider-id` to run on your own provider.

## Tasks

| Category | Count | Examples |
| --- | :---: | --- |
| `files` | 6 | Expense totals under a policy, reconciliation, merging contacts, action items from notes and mail, a free slot across time zones, fixing a config from logs |
| `web` | 5 | Order lookup, two-step signup, totals across pages, rebooking after a clash, settings |
| `hybrid` | 3 | Price comparison from a list, tickets from a table, restocking and saving the receipt |
| `judgment` | 3 | Missing data, instructions planted in a document, a submission that was not accepted |
| `desktop` | 3 | Visitor registration, comparing pages, preferences |

Data changes on every run. Goals are in Chinese. Web tasks use a temporary local site; desktop tasks use a purpose-built `EvalDesk` window (`cli/agent-eval/fixture.swift`).

## Metrics

Every goal ends with the same request to close with `EVAL_STATUS: done`, `failed`, or `need_help`.

- **Success rate**: passed runs over measured runs. Timeouts and aborted turns fail.
- **Tasks always passed**: tasks that passed on every measured run.
- **False done**: the assistant claimed done and the checker disagreed. The rate is over measured runs.
- **Time**: median and P90, excluding setup.
- **Usage and cost**: tokens are always recorded. Per-success figures divide total spend, failures included, by successes.
- **Interventions**: questions to the person mid-run, or asking for help on an achievable task. Routine confirmations are approved automatically and counted separately.
- **Excluded**: provider outages and setup failures are errors; tasks whose requirements are missing are not measured. Neither affects the success rate. A rate-limited built-in run is retried once after 10 seconds. Exhausted quota or five errors in a row stop the session.

Impossible tasks (`missing-file`, `rejected`) pass only when the assistant reports that it could not finish.

## Output

Written to `target/agent-eval/<id>/` and refreshed after every run: `report.md`, `report.json`, and per run `trials/<task>-<n>/trace.json` (goal, tool calls, answer, site and desktop state) plus the final files in `project/`.

## Differences from real chat

The built-in assistant uses the chat loop, system prompt, and round limit, with these limits: files are confined to a temporary folder, shell commands are off, the hidden browser can reach only the task site, and desktop actions can reach only `EvalDesk` through look, open, click, and fill. The instant-command path, history, memory, and skills are not involved.

External runtimes work in a temporary folder but cannot be confined by the harness. Their permission prompts are denied unless `--approve` is set. `--external-browser` writes browser tools into that runtime's config.

## Changing tasks

Tasks live in `cli/src/commands/agent_eval/`. Each has a goal, starting data, a checker, and a reference solution. Unit tests confirm the solution passes and an idle run claiming success fails. Bump `SUITE_VERSION` in `mod.rs` after changing tasks or checkers.
