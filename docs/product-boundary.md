# Product boundary: Personal vs Team editions

**In Agent Doctor, talk to the AI assistants on this computer. When one breaks, repair it here.**

Agent Doctor is one codebase with a shared ops core. **Personal** and **team** ship as **separate install packages** (editions), not as an in-app mode switch.

Set `AGENT_DOCTOR_EDITION=personal|team` at build time (default: `personal`).

## This repository is the Agent Doctor client (locked)

The client is bound to Agent Doctor. The skills market, solutions, and the message queue are Agent Doctor capabilities and live in this client.

SkillLite in this repository is the sandbox only. SkillLite's agent is not part of this client. Chat uses Agent Doctor's own agent. Both personal and team builds include the sandbox switch (off by default): personal uses this computer's own login; team uses the selected subscription pool account and requires its proxy. The sandbox is local isolation only and does not turn this computer into a forwarding node.

Other projects connect later through the Agent Doctor API platform. That integration stays on the platform. This open-source repository does not gain another project's client, skills source, solutions channel, or message queue.

## Beginners are the default user (locked)

People using the desktop app are beginners. They do not read a terminal, and they do not know MCP, file paths, protocols, or CLI commands.

Design and copy are for that person.

1. Say what is wrong in one sentence, using words they already have: project, tool, cannot connect, needs a key.
2. Button labels name the change they will see, for example “Put in this project”. Do not label a control “Fix” when it cannot clear the problem.
3. After the click, show the result in the same place they clicked. If the warning is still there, say why in one plain sentence and what to tap next.
4. Commands, paths, and raw English errors are never the only explanation. Those can sit behind a details control.

Chat failures are diagnosed with [chat-experience.md](zh-CN/chat-experience.md). Do not add a special case for one error string.

## The Ask page is a shell (locked)

The Ask page hands the person's words to the agent and draws the process and the result. Deciding what this sentence needs, which tool to use, and whether to operate the computer stays with the agent.

The shell owns:

1. Projects, conversation, attachments, confirm cards, and stop.
2. Permission switches. When the person turns on “Use this computer”, attach the computer tools for that turn and let the model decide whether to use them.
3. Wiring the tools the person already allowed, and drawing each tool result on the step that produced it.

The shell does not judge the sentence before send:

1. Do not use keyword lists, app names, or verb tables to decide whether a turn gets a tool.
2. Do not add a classifier call in front of the main model to guess intent.
3. Do not take away a capability the agent could use because the shell thinks the sentence is a question or a file read.

Example: keyword rules once decided which sentences used computer use. A sentence that missed the list never received the computer tools, so the shell blocked the agent. With the switch on, the tools now ride every turn and the model decides.

## Shared core

| Capability | Meaning |
|------------|---------|
| **doctor** | Discover runtimes, probe config/gateway drift, explain failures |
| **repair** | Backup → typed playbook fixes → re-probe → audit (ops repair, not a “butler”) |
| **workspace** | Project isolation so memories/MCP/skills do not cross-contaminate |

## Personal edition

| | |
|--|--|
| **Package** | `AGENT_DOCTOR_EDITION=personal` (default) |
| **Entry** | Agent Doctor desktop + CLI |
| **Wiring** | Personal provider only (no team subscription pool) |
| **Value** | When agents break: diagnose, repair, keep projects isolated |
| **Built-in service** | “Official” membership may show the remaining included tokens and expiry date needed to understand whether the service is available |
| **Do not** | Become a multi-provider proxy marketplace, a general-purpose usage analytics dashboard, or offer local model deployment |

Personal provider means: wire an endpoint + key + model, verify, write runtime configs, and repair schema/gateway wiring. **URL/model templates** (DeepSeek, OpenRouter, …) are fine as fill-in helpers.

## Team edition (enterprise)

| | |
|--|--|
| **Package** | `AGENT_DOCTOR_EDITION=team` |
| **Entry** | Enterprise-customized desktop + CLI |
| **Wiring** | The same model services as personal, plus the subscription pool |
| **Value** | Named subscription accounts on this computer, and local models shared on the same network |
| **Increments** | Subscription pool (Claude / Codex / Gemini keys); local model deployment; SkillLite sandbox |

The subscription pool, local deployment, and the SkillLite sandbox live in this repository. The sandbox provides local isolation on the current project only and does not turn a computer into a forwarding node. The team package is bound to Agent Doctor. Forwarding nodes and connections to other projects wait for the API platform.

## Wiring pipeline (within an edition)

LLM wiring still goes through **`apply_mode_switch`**: resolve credentials → write overlay → project each runtime → effectors → LLM probe. The edition gate refuses the other path (personal package cannot apply team; team package cannot apply personal).

Team OpenClaw/Codex/Hermes default model is a routable id (not bare `default`). Additive slots:

| Runtime | Slots | Pointer |
|---------|-------|---------|
| OpenClaw | team slot + `personal` | `agents.defaults.model.primary` |
| Codex | `model_providers.company` + `personal` | `model_provider` |
| Hermes | `~/.hermes/agent-doctor-slots.yaml` | `model.base_url` / `model.default` |

Doctor probes: `mode.overlay_mismatch`, `runtime.env_stale` (OpenClaw keys), `runtime.model_unroutable`. See issue [#46](https://github.com/EXboys/agent-doctor/issues/46).

## Profile state (do not mix)

| File | Role |
|------|------|
| `{config_dir}/agent-doctor/settings.db` + local secrets file | **Authoritative** Doctor settings and secrets (`secrets.json` on Unix, DPAPI `secrets.dpapi` on Windows) |
| `~/.config/agent-doctor/profile.env` | Legacy active runtime overlay projection |
| `~/.config/agent-doctor/company-profile.env` | Legacy durable team baseline projection |
| `~/.config/agent-doctor/providers.json` | Legacy personal providers metadata (keys in local secrets vault) |
| `~/.config/agent-doctor/settings.db` | Team gateway URL and key, when a company gateway is configured |

Skills belong to Agent Doctor. A saved sync address can override the default. Mount uses the local cache.

Workspace **company baseline** drift checks against `company-profile.env` only.

## Narrative rules

1. Default story: in Agent Doctor, talk to the AI assistants on this computer; when one breaks, repair it here. Doctor / repair / workspace stay the typed machinery underneath.
2. The subscription pool and local model deployment ship only in the **team** edition.
3. UI copy for personal setup stays in wiring/repair language (“endpoint”, “verify”, “apply to runtimes”), not marketplace language (“pick a provider plan”).
4. Hermes scene `profile` presets (local model scenes) are workspace/dev convenience, not a personal proxy catalog — keep them scoped to Hermes scene switching.

## Desktop build

```bash
cd desktop
npm run tauri:build:personal   # personal — com.agentdoctor.app → desktop/ CDN
npm run tauri:build:team       # enterprise — com.agentdoctor.team → desktop-team/ CDN
```

Bundle ID and updater endpoints are edition-specific so the two packages never share updates. See [desktop-auto-update.md](desktop-auto-update.md).
