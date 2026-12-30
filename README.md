# Agent Doctor

**In Agent Doctor, talk to the AI assistants on this computer. When one breaks, repair it here.**

Those assistants include OpenClaw, Hermes, Claude Code, Codex, and DeepSeek Harness. Chat is where you talk to them. If several are installed, Agent Doctor also connects them to your model service and keeps each project's memory and skills separate. When one breaks, it backs up the config, applies a known fix, and checks again.

![Agent Doctor desktop — environment health, runtime inventory, and suggested repairs](docs/screenshot-desktop.png)

**Personal (default package):** the desktop chat plus the CLI. Talk in a project, keep a knowledge base, and schedule a sentence for later. Connect your own model service, keep projects apart, and repair on this computer when something breaks.

**Team (separate package):** the same desktop and CLI, plus a subscription pool, local model deployment, and the SkillLite sandbox on this computer. Personal and team ship as two installers. The app does not switch between them.

Product boundary: [docs/product-boundary.md](docs/product-boundary.md) · 中文：[docs/zh-CN/product-boundary.md](docs/zh-CN/product-boundary.md)

```bash
agent-doctor doctor                              # Diagnose: installed runtimes, config paths, gateway wiring
agent-doctor repair hermes                       # Repair: probes + safe preview (no writes)
agent-doctor repair hermes --apply               # Backup, rule playbook, re-probe, audit
agent-doctor repair hermes --rollback            # Restore latest backup (or --backup <id>)
agent-doctor ask hermes "why is the gateway down?"  # One-shot check via the runtime
agent-doctor workspace status                    # Project isolation / memory bleed
agent-doctor setup --url ... --key ...           # Write this computer's model service
```

[License: MIT](LICENSE) · [Roadmap](docs/ROADMAP.md) · [Repair safety](docs/repair-safety.md)

---

## Desktop

The Tauri app uses the same Rust core as the CLI. Two windows:

| Window | What it does |
| --- | --- |
| **Chat** | The daily window. Projects on the left, the conversation in the middle, the current folder on the side. Knowledge base, scheduled tasks, skills and tools. A signed-in computer can take a sentence from Feishu. Voice is in settings. |
| **Home** | Tray window. Health, then Agent, resources, model service, and projects. Scan, diagnose, confirm a repair. |

Personal builds show your model service. Team builds add the subscription pool, local deployment, and the SkillLite sandbox. Each package has its own update channel.

```bash
cd desktop && npm install
npm run tauri:dev:personal   # personal package
npm run tauri:dev:team       # team package
```

See [desktop/README.md](desktop/README.md).

---

## Team package

The team installer adds a subscription pool, local model deployment, and the SkillLite sandbox (sandbox only, for local isolation on the current project) on top of doctor / repair / workspace. It does not talk to a separate control plane, and it does not turn a computer into a forwarding node.

See [docs/enterprise.md](docs/enterprise.md) and [docs/product-boundary.md](docs/product-boundary.md).

---

## Status

**Pre-1.0** — desktop chat and the CLI are usable. Current release: [GitHub Releases](https://github.com/EXboys/agent-doctor/releases).

**Shipped:** discovery and probes for OpenClaw, Hermes, DeepSeek Harness, Claude Code, and Codex; `repair --apply` / `--rollback` with backups; desktop chat (projects, knowledge, scheduled tasks, skills and tools, voice, Feishu to this computer); home window for scan and repair; separate personal and team installers; workspace isolation; Browser MCP; team subscription pool, local deployment, and SkillLite sandbox; read-only `remote` doctor over SSH.

**Not yet:** remote repair over SSH, or auto-filling secrets. API keys are stored in a **local secrets file** next to `settings.db` (`secrets.json` on macOS/Linux with mode `0600`; DPAPI-protected `secrets.dpapi` on Windows — no Keychain / Credential Manager prompts). Legacy `.env` migrates once. See [docs/ROADMAP.md](docs/ROADMAP.md).

Repair writes stay typed: backup first, no free-form shell, secrets redacted before AI analysis. Missing keys get a `.env` placeholder and a local guide — you paste the secret. — [docs/repair-safety.md](docs/repair-safety.md).

Each probe is paired with a rule that knows the fix, and the rules are catalogued so a "green but broken" report can be traced: [docs/install-diagnosis-rules.md](docs/install-diagnosis-rules.md).

---

## Roadmap

Agent Doctor is built toward one general interaction layer on this computer, combining six pillars under the same shell:

1. **Continuous perception** — feed change-driven recent frames with timestamps and accessibility refs while talking or acting, instead of waiting for one-off request-and-screenshot loops.
2. **Bounded actions** — switches grant permission, background mode is the default, costly actions ask first, and batched steps stop on unexpected dialogs or focus changes.
3. **Post-step verification** — check the real state of the target app after each step so a silent drop never reports done, tracked on every release by the fixed 48-task local acceptance suite (`agent-doctor computer-eval`, [docs/computer-eval.md](docs/computer-eval.md)).
4. **Interruptible conversation** — chat, screen actions, files, web pages, and other local assistants share one conversation; the person can interrupt, pause, or take over at any time, with common actions moving to a local fast path.
5. **Project memory** — keep each project's memory, knowledge base, tools, and skills separate, and turn repeated working steps into reusable local skills.
6. **Self-repair** — detect broken local runtimes, configs, keys, and gateways; back up first, apply typed fixes, re-probe, and roll back cleanly.

Detailed milestones: [docs/ROADMAP.md](docs/ROADMAP.md).

---

## Why Agent Doctor?

One computer often runs **several** agents:

| Runtime | Typical config |
| --- | --- |
| [OpenClaw](https://github.com/openclaw/openclaw) | `~/.openclaw/openclaw.json` |
| [Hermes Agent](https://github.com/nousresearch/hermes-agent) | `~/.hermes/config.yaml` |
| [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness) (`dsh`) | `~/.dsh/settings.yaml` |
| [Claude Code](https://docs.anthropic.com/en/docs/claude-code) | `~/.claude/settings.json` |
| Codex CLI | `~/.codex/config.toml` |

Each one has its own install path, model service, skills, and way of breaking. In Agent Doctor, talk to the AI assistants on this computer. When one breaks, repair it here. Agent Doctor answers:

- What is installed on this laptop?
- Where do configs live?
- Why did this agent stop working, and can we repair it safely?
- Are projects isolated (workspace), or is memory/MCP bleeding across them?
- *(Team)* Which Claude, Codex, or Gemini accounts are in the subscription pool on this computer?
- *(Team)* Can the computers on this network run a local model together?

```text
  Your laptop
 ┌──────────────────────────────────────────┐
 │ Agent Doctor                             │
 │ talk to them · repair them               │
 └───────────────────┬──────────────────────┘
                     │
   OpenClaw · Hermes · DeepSeek Harness · Claude Code · Codex
```

---

## Relationship to other tools

| Project | Scope |
| --- | --- |
| **[ClawPanel](https://github.com/qingchencloud/clawpanel)** | Rich GUI for OpenClaw + Hermes |
| **[ClawPal](https://github.com/lay2dev/clawpal)** | OpenClaw desktop config companion |
| **Agent Doctor** | **In Agent Doctor, talk to the AI assistants on this computer. When one breaks, repair it here. The team package adds a subscription pool, local deployment, and the SkillLite sandbox.** |

---

## 中文

**在 Agent Doctor 里，跟这台电脑上的 AI 助手说话。它们坏了，也在这里修好。**

这些助手包括 OpenClaw、Hermes、Claude Code、Codex、DeepSeek Harness。平时在问答窗口跟它们说话。装了好几个时，Agent Doctor 会帮你接上模型服务，并让每个项目的记忆和技能分开。坏了就先备份，再按固定步骤修，然后复检。

- **个人版**：单独安装包。在项目里说话，留知识库，定时再发一句。接上你自己的模型服务，项目分开，坏了能查、能修。
- **团队版**：另一套安装包。和个人版同一套模型服务，另外有订阅池、本地部署和 SkillLite 沙箱。两套包各自更新。

桌面有两个窗口：问答是平时用的；托盘里的主页用来扫描和修复。产品边界：[docs/zh-CN/product-boundary.md](docs/zh-CN/product-boundary.md)。

```bash
agent-doctor doctor                              # 诊断
agent-doctor repair hermes                       # 修复预览（不写文件）
agent-doctor repair hermes --apply               # 备份 + 规则修复 + 复检
agent-doctor repair hermes --rollback            # 从备份恢复
agent-doctor ask hermes "网关为什么连不上？"
agent-doctor workspace status
agent-doctor setup --url ... --key ...           # 把模型服务写到本机
```

**路线图**：围绕**连续感知、有边界的动作、步后核验、可打断的对话、项目记忆、坏了能修**六件事，把本机对话、操作屏幕、项目隔离与故障修复收进同一套壳（详见 [docs/zh-CN/README.md](docs/zh-CN/README.md#路线图)）。

团队版说明见 [docs/enterprise.md](docs/enterprise.md)。完整中文说明：[docs/zh-CN/README.md](docs/zh-CN/README.md)。

---

## Development

```bash
# CLI
cargo run -p agent-doctor -- doctor

# Local CI checks (fmt / clippy / test)
make check
# or: ./scripts/check.sh cli

# Desktop (requires Node.js)
cd desktop && npm install && npm run tauri:dev:personal
```

See [docs/development.md](docs/development.md), [docs/ROADMAP.md](docs/ROADMAP.md), [docs/install.md](docs/install.md), [cli/README.md](cli/README.md), [desktop/README.md](desktop/README.md), and [CONTRIBUTING.md](CONTRIBUTING.md).

## Install

Prebuilt CLI and desktop bundles are published to [GitHub Releases](https://github.com/EXboys/agent-doctor/releases). Mainland China auto-update prefers the CDN endpoint — see [docs/desktop-auto-update.md](docs/desktop-auto-update.md).

```bash
# Latest CLI (pick the pattern for your OS — see docs/install.md)
gh release download --repo EXboys/agent-doctor --pattern 'agent-doctor-*-macos-arm64.tar.gz'
tar -xzf agent-doctor-*-macos-arm64.tar.gz && chmod +x agent-doctor
./agent-doctor doctor
```

## License

MIT — see [LICENSE](LICENSE).
