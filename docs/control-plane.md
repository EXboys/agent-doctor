# Control Plane Charter

**In Agent Doctor, talk to the AI assistants on this computer. When one breaks, repair it here.**

在 Agent Doctor 里，跟这台电脑上的 AI 助手说话。它们坏了，也在这里修好。

That sentence is the public identity. README, this charter, and [coverage-discipline.md](coverage-discipline.md) share it. Product scope lives in [product-boundary.md](product-boundary.md). Write safety lives in [repair-safety.md](repair-safety.md). Coverage growth lives in [coverage-discipline.md](coverage-discipline.md).

Internally, Agent Doctor is the control plane that keeps that sentence true. Chat is where the person talks to the assistants. Typed repair is how a broken assistant gets fixed. Underneath, Agent Doctor still manages install, configuration, health, and recovery of local AI resources: agent runtimes (OpenClaw, Hermes, DeepSeek Harness, Claude Code, Codex, and the other registered adapters), compute backends (exo, Ollama, llama.cpp, cloud APIs), and tool surfaces (MCP, skills).

Do not put “control plane”, “wedge”, or “AI OS” in user-facing copy. Public wording stays the sentence above.

## Layer ownership

| Layer | Contents | Agent Doctor's role |
|-------|----------|---------------------|
| L4 | Life entry: calendar, messaging, home control | **Never own.** Consume events only (e.g. one Feishu sentence routed to this computer) |
| L3 | Agent runtimes | **Talk and manage**: the person talks to the assistant in chat, then install, configure, diagnose, repair, recover |
| L2 | Compute and models | **Manage**: personal out-of-box brain (see [zh-CN/exo-cluster.md](zh-CN/exo-cluster.md)) |
| L1 | OS and hardware | **Consume OS APIs only.** Never ship an OS, drivers, or kernel services |

Every managed layer is arbitrated horizontally. Agent Doctor does not compete vertically inside any layer it manages.

## Talk in Agent Doctor, repair in Agent Doctor (locked)

Two paths serve the same sentence.

**Talk.** The Ask page is a shell ([product-boundary.md](product-boundary.md)). The person types a sentence. The shell hands those words to an assistant and draws the result. When that assistant is an installed runtime, the runtime still runs its own process and its own agent loop. When nothing else is installed, or when the job is to explain this computer, the built-in `doctor` agent answers. Chat may write project files behind a permission card. Chat never writes runtime configs.

**Repair.** When an assistant breaks, runtime configs, installs, and recovery stay on the typed repair path: backup → playbook → re-probe → audit. No free-form shell. No silent writes.

- External agent runtimes run their own processes and their own agent loops.
- Inference engines own their schedulers, model placement internals, and device access.
- Agent Doctor owns the state **around** those runtimes: discovery, configuration, policy, health, backup and rollback, audit.
- The built-in `doctor` agent is the steward's own voice for talk and deep diagnose. It is not a replacement coding runtime for Claude Code, Codex, or OpenClaw.

A feature that turns Agent Doctor into a competing inference scheduler, or that writes runtime configs from chat, is out of scope. Propose a new coding runtime in a separate project.

## Organs (internal architecture map)

The operating-system analogy is an internal map of responsibilities, not a marketing claim.

| OS organ | Agent Doctor equivalent |
|----------|-------------------------|
| Driver layer | Resource adapters (runtime + compute backend registry) |
| Device manager | Probes paired with the diagnosis rule catalog ([install-diagnosis-rules.md](install-diagnosis-rules.md)) |
| Service manager | Lifecycle: pinned on-demand download, daemon start/stop, orphan reclaim |
| Security model | Typed actions, backup before write, rollback, audit reports ([repair-safety.md](repair-safety.md)) |
| Scheduler | Scheduled tasks |
| Storage | `settings.db`, knowledge base, secrets file |
| IPC | Tauri commands, cross-window broadcasts |
| Daily window | Ask shell: the person talks to an assistant, permission cards, tool results on the step that produced them |

**Do not** call the product an "AI OS" in public copy. It invites two failure modes: fighting platform vendors on their marketing turf, and expectation lock-in — "since it is an OS, why not also own X" — which is the main scope-creep vector.

## North star: declared state + reconciliation loop

Today talk and repair are imperative: a person opens chat, or runs `doctor` and `repair`.

The organ that completes the identity is the **reconciliation loop** (the resident watch daemon):

1. Desired state is declared — explicitly by the user or by shipped defaults: which runtimes should be healthy, which compute cluster should be formed, which model should be placed.
2. The daemon continuously compares desired vs actual state.
3. Drift converges through the **same typed-action machinery** as manual repair: backup → typed fix → re-probe → audit. No silent writes, no free-form shell, ever.
4. Drift it cannot converge surfaces as one plain sentence plus a one-tap fix, per the beginners rule in [product-boundary.md](product-boundary.md).

Until the loop ships, chat, `doctor`, and `repair` are admission points into the same machinery — not a separate path. When the loop ships, manual flows remain the fallback, not a duplicate implementation. The loop exists so that a broken assistant can still be repaired in Agent Doctor without the person watching.

## Neutrality invariant

The steward's value depends on being neutral between vendors. Every deep cell (see [coverage-discipline.md](coverage-discipline.md)) inside a managed layer must stay replaceable by third-party equivalents and must not receive privileged APIs that peer resources cannot use. A bundled compute backend, for example, must not get exclusive placement endpoints that a user-installed backend lacks. The built-in `doctor` agent talks and diagnoses; it does not get a private repair path that peer runtimes cannot use.
