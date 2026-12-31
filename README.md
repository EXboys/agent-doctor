# Agent Doctor · 智能体管家

**智能体管家——管好你的 AI，让它们可靠替你操作电脑。**

**Your Agent Manager — manage your AIs and let them reliably run your computer.**

Agent Doctor manages the AI assistants installed on this computer — OpenClaw, Hermes, DeepSeek Harness, Claude Code, Codex, and more — and gives them one verifiable way to operate it. Through the desktop chat, or through the `computer` and `browser` MCP servers that Claude Code, Codex, Hermes, OpenClaw, and DeepSeek Harness can load, an assistant can use files, the shell, Chrome, and desktop apps. After each step Agent Doctor checks the real state of the target, so a step that did not take effect is not reported as done. When an assistant breaks, it backs up the config, applies a known fix, checks again, and can roll back.

[中文说明](docs/zh-CN/README.md) · [License: MIT](LICENSE) · [Roadmap](docs/ROADMAP.md) · [Computer-hand acceptance](docs/computer-eval.md) · [Repair safety](docs/repair-safety.md)

![Agent Doctor desktop — environment health, runtime inventory, and suggested repairs](docs/screenshot-desktop.png)

<!-- Demo slot: add the 45-second comparison video or GIF here once it is recorded. -->

---

## Why Agent Doctor?

One computer often runs **several** agents, and each has its own install path, model service, skills, and way of breaking:

| Runtime | Typical config |
| --- | --- |
| [OpenClaw](https://github.com/openclaw/openclaw) | `~/.openclaw/openclaw.json` |
| [Hermes Agent](https://github.com/nousresearch/hermes-agent) | `~/.hermes/config.yaml` |
| [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness) (`dsh`) | `~/.dsh/settings.yaml` |
| [Claude Code](https://docs.anthropic.com/en/docs/claude-code) | `~/.claude/settings.json` |
| Codex CLI | `~/.codex/config.toml` |

The runtime registry also covers Qoder, WorkBuddy, Pi, Antigravity, Cursor, and ZCode.

Most computer-use agents work by looking at pixels and clicking the screen, one screenshot at a time. Agent Doctor takes a different route: use the fastest reliable surface first, then verify what actually happened.

| | Pixel-only screen clicking | Agent Doctor |
| --- | --- | --- |
| **Speed** | Screenshot → model → click, for every step | Hybrid execution across file, shell, browser (Chrome CDP), and GUI (AX / UIA, OCR, pluggable visual grounder). In the macOS acceptance suite, hybrid workflows took ~68% fewer steps and ran ~1.8× faster than pure GUI |
| **Reliability** | Trusts that the action happened | Checks the real state of the target after each step; a step that did not take effect is not counted as done. macOS live suite: **95 / 95 passed, 0.0% false-done** |
| **Getting stuck** | Repeats the same failed click | Stops after 2 steps with no progress (`stuck`); when an accessibility target is missed, falls back to a shortcut, OCR, or the menu |
| **Interrupt and take over** | Hard to stop mid-run | Background mode by default (no pointer movement, no focus stealing); guide and dry-run modes; Esc / stop; full-duplex voice you can interrupt by speaking |
| **Safety and privacy** | Depends on the model | Shared safety gate for risky actions (payment, delete, send, credentials); privacy list keeps sensitive apps out of screenshots and reads; repair backs up first and can roll back |
| **Managing several agents** | Not covered | Discovers installed runtimes, wires the model service and MCP, keeps each project's memory and skills separate, repairs broken configs |
| **Skills that compound** | Starts over each time | Verified frequent workflows are turned into reusable skill drafts with replaceable parameters |

Numbers come from [docs/computer-eval.md](docs/computer-eval.md). The 95 / 95 result is the macOS live run. Windows and Linux pass the 32-task offline gate in CI; the Windows live run is still pending.

---

## Three pillars

### 1. Agent manager and governance

- **Discover and diagnose** — `agent-doctor doctor` lists installed runtimes, config paths, and gateway wiring. The runtime registry covers OpenClaw, Hermes, DeepSeek Harness, Claude Code, Codex, Qoder, WorkBuddy, Pi, Antigravity, Cursor, and ZCode.
- **Talk to them** — `agent-doctor ask` sends one request through Claude Code, Codex, DeepSeek Harness, Hermes, or OpenClaw. The desktop chat adds projects, a knowledge base, scheduled tasks, and skills and tools.
- **Keep projects apart** — `workspace` isolates memory, skills, and MCP per project for Hermes, Claude Code, Codex, and OpenClaw ([capability matrix](docs/capability-matrix.md)).
- **Repair safely** — `repair` previews first, then with `--apply` backs up, applies a typed fix, re-probes, and writes an audit record; `--rollback` restores a backup. No free-form shell, secrets redacted before AI analysis ([repair safety](docs/repair-safety.md)).
- **Wire MCP** — `agent-doctor mcp configure <runtime>` connects browser MCP for codex, claude-code, hermes, openclaw, or deepseek-harness. Inside Agent Doctor's chat, the computer MCP is attached when computer use is switched on.

This doctor / repair base is the trustworthy foundation under the computer hand.

### 2. Verifiable hybrid computer control

- **Hybrid fast path** — the built-in agent can use file tools (`read_file`, `write_file`, `search_replace`, `grep_files`), the shell, Chrome over CDP (`browser_*`), and desktop tools (`screen_*`). Steps pass results along with `artifact` / `{{prev_text}}` receipts.
- **Seeing the screen** — accessibility controls (AX on macOS, UIA on Windows), on-device OCR, and a pluggable visual grounder for icon-only controls. `screen_snapshot` numbers controls as `@eN`.
- **Post-step verification** — each step reports `verified` from the real state, not from the action saying it finished.
- **Self-heal and stuck guard** — AX misses fall back to shortcut / OCR / menu; 2 steps without progress stop with `stuck`.
- **Bounded actions** — modes are background (default), drive, guide, and dry-run. The same safety gate applies to the built-in agent and to external MCP.
- **Measured** — `agent-doctor computer-eval` scores pass rate and false-done rate against real state.

The `screen_*` tools are carried out by the running desktop app, so keep Agent Doctor desktop open when an external agent uses `agent-doctor mcp computer`.

### 3. Full-duplex voice and self-evolving skills

- **Voice** — on-device speech on macOS and Windows, plus a full-duplex live session with barge-in: speak while it is talking and it stops. Live duplex is off by default.
- **Self-evolving skills** — verified frequent desktop workflows are collected per app and drafted as skills (`source: computer-self-evolution`) with the surfaces involved and replaceable parameters, so they can be reused across models.

---

## Quick start

Prebuilt CLI and desktop bundles: [GitHub Releases](https://github.com/EXboys/agent-doctor/releases). Other platforms and desktop installers: [docs/install.md](docs/install.md).

```bash
# Latest CLI for macOS Apple Silicon (see docs/install.md for other platforms)
gh release download --repo EXboys/agent-doctor --pattern 'agent-doctor-*-macos-arm64.tar.gz'
tar -xzf agent-doctor-*-macos-arm64.tar.gz && chmod +x agent-doctor
./agent-doctor doctor
```

<details>
<summary>Install &amp; verify with a coding agent (Claude Code / Codex / Cursor)</summary>

Copy this prompt to your coding agent. `SHA256SUMS` is published starting with releases built after checksum support was added; existing releases (including v0.1.102 and earlier) do not have it, and the prompt stops if it is missing.

```text
Install & verify Agent Doctor

1. Detect this computer's operating system and CPU architecture. On macOS, check for Apple Silicon (hw.optional.arm64), even if the shell is running under Rosetta.
2. Find the latest stable release at https://github.com/EXboys/agent-doctor/releases/latest and pin all downloads to that same release tag. If I explicitly requested a beta, use the exact beta release I named from https://github.com/EXboys/agent-doctor/releases instead.
3. Select the CLI archive for this platform, where <version> is the tag without the leading v:
   - macOS Apple Silicon: agent-doctor-<version>-macos-arm64.tar.gz
   - macOS Intel: agent-doctor-<version>-macos-x86_64.tar.gz
   - Linux x86_64: agent-doctor-<version>-linux-x86_64.tar.gz
   - Windows x86_64: agent-doctor-<version>-windows-x86_64.zip
   If I also want the desktop app, choose only the personal edition:
   - macOS Apple Silicon: Agent.Doctor_<version>_aarch64.dmg
   - Windows x86_64: Agent.Doctor_<version>_x64-setup.exe
   - Linux x86_64: Agent.Doctor_<version>_amd64.AppImage or Agent.Doctor_<version>_amd64.deb
   Intel Macs have a CLI release only. If no matching asset exists, stop and tell me.
4. Download the selected files and SHA256SUMS from that same release into a new temporary directory. Compute SHA-256 (macOS: shasum -a 256 <file>; Linux: sha256sum <file>; Windows PowerShell: Get-FileHash <file> -Algorithm SHA256) and compare each file with the single SHA256SUMS entry whose filename exactly matches it. If SHA256SUMS or the entry is missing, or any checksum differs, stop immediately without extracting or running the downloads.
5. Only after successful verification, extract and install the CLI:
   - macOS/Linux: put agent-doctor in ~/.local/bin/agent-doctor and make it executable.
   - Windows: put agent-doctor.exe in %LOCALAPPDATA%\Programs\agent-doctor\agent-doctor.exe.
   If an installation already exists, ask me before replacing it. For the optional desktop app, copy Agent Doctor.app from the verified DMG to /Applications or ~/Applications on macOS, or use the normal installer or executable on Windows/Linux. Ask before using administrator privileges or permanently changing PATH.
6. Do not bypass system security prompts: do not remove macOS quarantine attributes, disable Gatekeeper or SmartScreen, or change execution policies. If the system blocks the installation, stop and tell me. Do not read, print, or upload local secrets, API keys, .env files, keychain items, or credential stores.
7. Run the installed agent-doctor doctor (use its full path if its directory is not on PATH) to check which runtimes were discovered. Run agent-doctor mcp status to check browser MCP, and check whether the current coding client already lists Agent Doctor's computer or browser MCP servers, without reading or displaying credentials. Do not run repairs, setup, or MCP configuration changes without asking me.
8. Report the installed version and locations, checksum verification results, discovered runtimes, MCP connection status, and anything that needs my attention. Mark anything you could not verify as unknown. Then remove the temporary download directory.
```

</details>

Manage your agents:

```bash
agent-doctor doctor                              # Diagnose: installed runtimes, config paths, gateway wiring
agent-doctor repair hermes                       # Repair: probes + safe preview (no writes)
agent-doctor repair hermes --apply               # Backup, rule playbook, re-probe, audit
agent-doctor repair hermes --rollback            # Restore latest backup (or --backup <id>)
agent-doctor ask hermes "why is the gateway down?"  # One-shot check via the runtime
agent-doctor workspace status                    # Project isolation / memory bleed
agent-doctor mcp configure codex                 # Wire browser MCP into a runtime
agent-doctor setup --url ... --key ...           # Write this computer's model service
```

Let an agent operate this computer:

```bash
agent-doctor mcp computer        # Computer MCP server (stdio); keep the desktop app open
agent-doctor mcp browser         # Browser MCP server (Chrome via CDP)
agent-doctor computer-eval --mode all   # Acceptance suite: pass rate and false-done rate
```

Point an MCP client at the `agent-doctor` binary with args `["mcp", "computer"]` (server name `computer`), the same way Agent Doctor wires it for its own chat runtimes.

---

## Desktop

The Tauri app uses the same Rust core as the CLI. Two windows:

| Window | What it does |
| --- | --- |
| **Chat** | The daily window. Projects on the left, the conversation in the middle, the current folder on the side. Knowledge base, scheduled tasks, skills and tools. A signed-in computer can take a sentence from Feishu. Voice is in settings. |
| **Home** | Tray window. Health, then Agent, resources, model service, and projects. Scan, diagnose, confirm a repair. |

**Personal (default package):** the desktop chat plus the CLI. **Team (separate package):** adds a subscription pool, local model deployment, and the SkillLite sandbox. Personal and team ship as two installers; the app does not switch between them. Product boundary: [docs/product-boundary.md](docs/product-boundary.md) · 中文：[docs/zh-CN/product-boundary.md](docs/zh-CN/product-boundary.md) · [docs/enterprise.md](docs/enterprise.md).

```bash
cd desktop && npm install
npm run tauri:dev:personal   # personal package
npm run tauri:dev:team       # team package
```

See [desktop/README.md](desktop/README.md).

### Team package

The team installer adds a subscription pool, local model deployment, and the SkillLite sandbox (sandbox only, for local isolation on the current project) on top of doctor / repair / workspace. It does not talk to a separate control plane, and it does not turn a computer into a forwarding node. Each package has its own update channel.

See [docs/enterprise.md](docs/enterprise.md) and [docs/product-boundary.md](docs/product-boundary.md).


---

## Architecture

```text
desktop chat / voice / island          external agents (Claude Code, Codex, Hermes, ...)
            │                                   │  MCP: computer / browser
            ▼                                   ▼
cli (agent-doctor) ─────────────► agent-doctor-prompt · agent-doctor-kernel · agent-doctor-mcp
                                            │
              ┌─────────────────────────────┼──────────────────────────┐
              ▼                             ▼                          ▼
   agent-doctor-computer          agent-doctor-repair          agent-doctor-live
   AX/UIA · OCR · grounder        backup · fix · rollback      full-duplex · barge-in
   privacy · watch                (trustworthy base)           (agent-doctor-voice)
              └─────────────────────────────┼──────────────────────────┘
                                            ▼
                    agent-doctor-core (discovery · workspace · safety gate · skills)
```

| Crate | Role |
| --- | --- |
| `agent-doctor-core` | Runtime discovery, doctor model, workspace isolation, secret masking, computer-use prefs, safety gate, skills |
| `agent-doctor-computer` | The computer hand: screenshots, AX/UIA, input, privacy masking, learned app hints |
| `agent-doctor-ocr` | On-device OCR (macOS Vision / Windows OCR) |
| `agent-doctor-mcp` | `browser_*` and `screen_*` MCP tools, Chrome CDP, hybrid step receipts |
| `agent-doctor-kernel` | Multi-surface execution loop (file, shell, browser, computer) and tool executor |
| `agent-doctor-repair` | Repair playbooks, backup and rollback |
| `agent-doctor-prompt` | Ask / chat sessions, external runtime backends, MCP wiring |
| `agent-doctor-live` / `agent-doctor-voice` | Full-duplex live voice sessions and on-device audio |
| `agent-doctor-cluster` / `agent-doctor-proxy` | Team local / LAN compute; proxy env for child agent CLIs |

Details: [crates/README.md](crates/README.md).

---

## Status

**Pre-1.0** — desktop chat and the CLI are usable. Current release: [GitHub Releases](https://github.com/EXboys/agent-doctor/releases).

**Shipped:** discovery and probes for the registered runtimes; `repair --apply` / `--rollback` with backups; desktop chat (projects, knowledge, scheduled tasks, skills and tools, voice, Feishu to this computer); home window for scan and repair; computer hand with post-step verification and the `computer-eval` suite; Browser MCP and computer MCP; separate personal and team installers; workspace isolation; team subscription pool, local deployment, and SkillLite sandbox; read-only `remote` doctor over SSH.

**Platforms:** macOS live acceptance 95 / 95. Windows / Linux offline gate 32 / 32 in CI. Windows live acceptance is pending a Windows host.

**Not yet:** remote repair over SSH, or auto-filling secrets. API keys are stored in a **local secrets file** next to `settings.db` (`secrets.json` on macOS/Linux with mode `0600`; DPAPI-protected `secrets.dpapi` on Windows — no Keychain / Credential Manager prompts). Legacy `.env` migrates once. See [docs/ROADMAP.md](docs/ROADMAP.md).

Repair writes stay typed: backup first, no free-form shell, secrets redacted before AI analysis. Missing keys get a `.env` placeholder and a local guide — you paste the secret. — [docs/repair-safety.md](docs/repair-safety.md).

Each probe is paired with a rule that knows the fix, and the rules are catalogued so a "green but broken" report can be traced: [docs/install-diagnosis-rules.md](docs/install-diagnosis-rules.md).

---

## Roadmap

Agent Doctor is built toward one general interaction layer on this computer, combining six pillars under the same shell:

1. **Continuous perception** — feed change-driven recent frames with timestamps and accessibility refs while talking or acting, instead of waiting for one-off request-and-screenshot loops.
2. **Bounded actions** — switches grant permission, background mode is the default, costly actions ask first, and batched steps stop on unexpected dialogs or focus changes.
3. **Post-step verification** — check the real state of the target app after each step so a silent drop never reports done, tracked on every release by the acceptance suite (`agent-doctor computer-eval`, [docs/computer-eval.md](docs/computer-eval.md)).
4. **Interruptible conversation** — chat, screen actions, files, web pages, and other local assistants share one conversation; the person can interrupt, pause, or take over at any time, with common actions moving to a local fast path.
5. **Project memory** — keep each project's memory, knowledge base, tools, and skills separate, and turn repeated working steps into reusable local skills.
6. **Self-repair** — detect broken local runtimes, configs, keys, and gateways; back up first, apply typed fixes, re-probe, and roll back cleanly.

Detailed milestones: [docs/ROADMAP.md](docs/ROADMAP.md).

---

## Relationship to other tools

| Project | Scope |
| --- | --- |
| **[ClawPanel](https://github.com/qingchencloud/clawpanel)** | Rich GUI for OpenClaw + Hermes |
| **[ClawPal](https://github.com/lay2dev/clawpal)** | OpenClaw desktop config companion |
| **Agent Doctor** | **Your Agent Manager: manage the AI assistants on this computer, repair them when they break, and let them reliably operate this computer. The team package adds a subscription pool, local deployment, and the SkillLite sandbox.** |

---

## 中文

**智能体管家——管好你的 AI，让它们可靠替你操作电脑。**

Agent Doctor 管好这台电脑上装的 AI 助手（OpenClaw、Hermes、DeepSeek Harness、Claude Code、Codex 等），并给它们一条可核验的路去操作电脑：文件、命令行、Chrome 和桌面应用都能用。每一步之后核对目标的真实状态，没生效就不算完成。助手坏了，先备份配置，按固定步骤修，再复检，也能回滚。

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
agent-doctor mcp computer                        # 电脑操控 MCP（需打开桌面端）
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

To let a coding agent install and verify Agent Doctor, use the prompt in [Quick start](#quick-start). Checksums and verification are described in [docs/install.md](docs/install.md#verify-downloads).

Prebuilt CLI and desktop bundles are published to [GitHub Releases](https://github.com/EXboys/agent-doctor/releases). Mainland China auto-update prefers the CDN endpoint — see [docs/desktop-auto-update.md](docs/desktop-auto-update.md).

```bash
# Latest CLI (pick the pattern for your OS — see docs/install.md)
gh release download --repo EXboys/agent-doctor --pattern 'agent-doctor-*-macos-arm64.tar.gz'
tar -xzf agent-doctor-*-macos-arm64.tar.gz && chmod +x agent-doctor
./agent-doctor doctor
```

## License

MIT — see [LICENSE](LICENSE).
