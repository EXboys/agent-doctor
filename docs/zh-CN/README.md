# Agent Doctor · 智能体管家 中文说明

**智能体管家——管好你的 AI，让它们可靠替你操作电脑。**

**Your Agent Manager — manage your AIs and let them reliably run your computer.**

Agent Doctor 管好这台电脑上装的 AI 助手（OpenClaw、Hermes、DeepSeek Harness、Claude Code、Codex 等），并给它们一条可核验的路去操作电脑。你可以在桌面问答里让它们干活，也可以让 Claude Code、Codex、Hermes、OpenClaw、DeepSeek Harness 通过 `computer` 和 `browser` 两个 MCP 服务接入。文件、命令行、Chrome 和桌面应用都能用；每一步之后核对目标的真实状态，没生效就不算完成。助手坏了，先备份配置，按固定步骤修，再复检，也能回滚。

默认安装包是**个人版**。团队版是另一套安装包，多了订阅池、本地部署和 SkillLite 沙箱。边界见 [product-boundary.md](product-boundary.md)。

[English](../../README.md) · [本机手验收](computer-eval.md) · [路线图](../ROADMAP.md)

![Agent Doctor 桌面：环境健康度、Runtime 清单与待处理建议](../screenshot-desktop.png)

<!-- 演示位：45 秒对比视频或 GIF 录好后放在这里。 -->

## 为什么需要它

一台电脑上常常同时装着好几个 Agent，它们各有各的安装位置、模型服务、技能和坏法：

- **OpenClaw** — 常驻助手、技能、派活
- **Hermes** — 另一套 Agent
- **DeepSeek Harness** (`dsh`) — DeepSeek 官方的那一套
- **Claude Code** — 写代码的 Agent
- **Codex CLI** — 另一套写代码的 Agent

runtime 注册表还覆盖 Qoder、WorkBuddy、Pi、Antigravity、Cursor、ZCode。

多数电脑操控 Agent 靠看像素、点屏幕，一步截一张图。Agent Doctor 换了一条路：先走最快且可靠的执行面，再核对实际结果。

| | 纯像素点屏幕 | Agent Doctor（智能体管家） |
| --- | --- | --- |
| **速度** | 每一步都是截图 → 模型 → 点击 | 文件、命令行、浏览器（Chrome CDP）、图形界面（AX / UIA、OCR、可插拔视觉定位）混合执行。macOS 验收中，混合流程比纯 GUI 步数约少 68%，约快 1.8 倍 |
| **可靠性** | 默认动作已经生效 | 每步之后核对目标真实状态，没生效不算完成。macOS 真机验收 **95 / 95 通过，误报完成率 0.0%** |
| **卡住** | 反复点同一个失败位置 | 连续 2 步无进展就停下（`stuck`）；无障碍目标没命中时，改走快捷键、OCR 或菜单 |
| **打断与接管** | 中途难停 | 默认后台模式（不动鼠标、不抢焦点）；另有指引、预演模式；Esc / 停止；全双工语音，开口就能打断 |
| **安全与隐私** | 取决于模型 | 付款、删除、发送、凭据等高风险动作过同一道安全门；隐私名单里的敏感应用不截图、不读取；修复先备份、可回滚 |
| **多个 Agent 的治理** | 不管 | 发现已装的 runtime，接好模型服务和 MCP，每个项目的记忆和技能分开，配置坏了能修 |
| **技能复利** | 每次从头来 | 已验证的高频操作整理成可复用的技能草稿，带可替换参数 |

数据来自 [computer-eval.md](computer-eval.md)。95 / 95 是 macOS 真机结果。Windows / Linux 在 CI 中通过 32 项离线门禁；Windows 真机验收尚未执行。

## 三大核心能力

### 1. 智能体管家与治理

- **发现与诊断** — `agent-doctor doctor` 列出已装 runtime、配置路径和网关接线。runtime 注册表覆盖 OpenClaw、Hermes、DeepSeek Harness、Claude Code、Codex、Qoder、WorkBuddy、Pi、Antigravity、Cursor、ZCode。
- **跟助手说话** — `agent-doctor ask` 通过 Claude Code、Codex、DeepSeek Harness、Hermes 或 OpenClaw 发一次请求。桌面问答还有项目、知识库、定时任务、技能和工具。
- **项目分开** — `workspace` 为 Hermes、Claude Code、Codex、OpenClaw 按项目隔离记忆、技能和 MCP（见 [capability-matrix.md](../capability-matrix.md)）。
- **安全修复** — `repair` 先预览；加 `--apply` 后备份、按固定步骤修、复检并写审计记录；`--rollback` 从备份恢复。不执行自由 shell，交给 AI 分析前先脱敏（见 [repair-safety.md](../repair-safety.md)）。
- **接 MCP** — `agent-doctor mcp configure <runtime>` 为 codex、claude-code、hermes、openclaw、deepseek-harness 接入浏览器 MCP。在 Agent Doctor 问答里打开电脑操控开关后，会接入电脑 MCP。

原来的诊断、修复能力，是电脑操控之下可信赖的底座。

### 2. 可核验的混合电脑操控

- **混合快路径** — 内置 Agent 可用文件工具（`read_file`、`write_file`、`search_replace`、`grep_files`）、命令行、Chrome CDP（`browser_*`）和桌面工具（`screen_*`）。步骤之间用 `artifact` / `{{prev_text}}` 回执传递结果。
- **看屏幕** — 无障碍控件（macOS AX、Windows UIA）、本机 OCR，以及针对纯图标控件的可插拔视觉定位。`screen_snapshot` 把控件编号为 `@eN`。
- **步后核验** — 每步按真实状态回报 `verified`，不看动作自己说的「完成」。
- **自愈与防卡死** — AX 未命中时回退到快捷键 / OCR / 菜单；连续 2 步无进展以 `stuck` 停下。
- **有边界的动作** — 后台（默认）、驱动、指引、预演四种模式。内置 Agent 和外部 MCP 走同一道安全门。
- **有数据** — `agent-doctor computer-eval` 按真实状态统计通过率和误报完成率。

`screen_*` 由正在运行的桌面端执行，外部 Agent 使用 `agent-doctor mcp computer` 时请保持 Agent Doctor 桌面端打开。

### 3. 全双工语音与自进化技能

- **语音** — macOS / Windows 本机语音，以及带打断的全双工实时会话：它在说的时候你开口，它就停。实时全双工默认关闭。
- **自进化技能** — 按应用收集已验证的高频桌面操作，整理成技能草稿（`source: computer-self-evolution`），写明涉及的执行面和可替换参数，可跨模型复用。

## 快速开始

预编译 CLI 和桌面安装包见 [GitHub Releases](https://github.com/EXboys/agent-doctor/releases)。其他平台见 [install.md](../install.md)。

```bash
# macOS Apple Silicon 最新 CLI
gh release download --repo EXboys/agent-doctor --pattern 'agent-doctor-*-macos-arm64.tar.gz'
tar -xzf agent-doctor-*-macos-arm64.tar.gz && chmod +x agent-doctor
./agent-doctor doctor
```

<details>
<summary>交给 Coding Agent 安装并体检（Claude Code / Codex / Cursor）</summary>

将下面这段提示词复制给你的 Coding Agent。加入校验支持后发布的新版本会附带 `SHA256SUMS`；已有版本（包括 v0.1.102 及更早版本）没有该文件，缺少时提示词会要求停止安装。

```text
Install & verify Agent Doctor

1. 检测这台电脑的操作系统和 CPU 架构。在 macOS 上，即使当前 Shell 运行在 Rosetta 下，也要检查 hw.optional.arm64，确认实际是否为 Apple Silicon。
2. 从 https://github.com/EXboys/agent-doctor/releases/latest 找到最新稳定版，后续所有文件都从同一个 Release 标签下载。如果我明确指定了某个 beta 版本，则改用 https://github.com/EXboys/agent-doctor/releases 中我指定的那个版本。
3. 选择对应平台的 CLI 压缩包，其中 <version> 是去掉开头 v 的版本号：
   - macOS Apple Silicon：agent-doctor-<version>-macos-arm64.tar.gz
   - macOS Intel：agent-doctor-<version>-macos-x86_64.tar.gz
   - Linux x86_64：agent-doctor-<version>-linux-x86_64.tar.gz
   - Windows x86_64：agent-doctor-<version>-windows-x86_64.zip
   如果我还需要桌面应用，只选择个人版：
   - macOS Apple Silicon：Agent.Doctor_<version>_aarch64.dmg
   - Windows x86_64：Agent.Doctor_<version>_x64-setup.exe
   - Linux x86_64：Agent.Doctor_<version>_amd64.AppImage 或 Agent.Doctor_<version>_amd64.deb
   Intel Mac 只提供 CLI 发布包。如果没有匹配的安装包，停止并告诉我。
4. 从同一个 Release 下载所选文件和 SHA256SUMS，放入一个新建的临时目录。计算 SHA-256（macOS：shasum -a 256 <文件>；Linux：sha256sum <文件>；Windows PowerShell：Get-FileHash <文件> -Algorithm SHA256），与 SHA256SUMS 中文件名完全一致的唯一一条记录比对。如果缺少 SHA256SUMS 或对应记录，或者任何校验值不一致，立即停止，不要解压或运行下载的文件。
5. 校验成功后才解压并安装 CLI：
   - macOS/Linux：将 agent-doctor 放到 ~/.local/bin/agent-doctor，并添加可执行权限。
   - Windows：将 agent-doctor.exe 放到 %LOCALAPPDATA%\Programs\agent-doctor\agent-doctor.exe。
   如果已经安装过，替换前先询问我。可选的桌面应用：macOS 上把已校验 DMG 中的 Agent Doctor.app 复制到 /Applications 或 ~/Applications；Windows/Linux 上使用正常的安装程序或可执行文件。使用管理员权限或永久修改 PATH 前先询问我。
6. 不要绕过系统安全提示：不要删除 macOS 隔离属性、不要关闭 Gatekeeper 或 SmartScreen、不要修改执行策略。如果系统阻止安装，停止并告诉我。不要读取、输出或上传本地密钥、API Key、.env 文件、钥匙串内容或其他凭据。
7. 运行安装好的 agent-doctor doctor（如果所在目录不在 PATH 中，使用完整路径），检查发现了哪些运行时。运行 agent-doctor mcp status 检查浏览器 MCP，并检查当前 Coding Agent 是否已列出 Agent Doctor 的 computer 或 browser MCP 服务，过程中不要读取或显示凭据。未经我同意，不要执行修复、初始设置或修改 MCP 配置。
8. 汇报安装的版本和位置、校验结果、发现的运行时、MCP 接入状态，以及需要我处理的事项。无法确认的内容标记为未知。最后删除临时下载目录。
```

</details>

管好你的 AI：

```bash
agent-doctor doctor
agent-doctor repair openclaw --apply
agent-doctor ask hermes "网关为什么连不上？"
agent-doctor workspace status
agent-doctor mcp configure codex
agent-doctor setup --url https://gateway.example.com --key ...
agent-doctor sync
```

让 AI 操作这台电脑：

```bash
agent-doctor mcp computer               # 电脑操控 MCP（stdio），需打开桌面端
agent-doctor mcp browser                # 浏览器 MCP（Chrome CDP）
agent-doctor computer-eval --mode all   # 验收套件：通过率与误报完成率
```

在 MCP 客户端里把命令指向 `agent-doctor`，参数填 `["mcp", "computer"]`（服务名 `computer`），和 Agent Doctor 给自己问答 runtime 接线的方式一致。

## 个人版与团队版

两套安装包，应用内不切换。

| | 个人版 | 团队版 |
|--|----------|----------|
| 安装包 | 默认 | 企业定制 |
| 入口 | 问答窗口 + CLI | 同一套桌面能力 |
| 价值 | 能说话、能接上、项目分开、坏了能修、能操作电脑 | 订阅池、本地部署、沙箱 |
| 模型 | 自己的模型服务 | 同一套模型服务，外加订阅池 |
| 增量 | 知识库、定时任务、飞书把话送到这台电脑 | 订阅池、本地部署、SkillLite 沙箱 |

## 桌面

和 CLI 共用同一套 Rust 内核。两个窗口：

| 窗口 | 作用 |
|------|------|
| **问答** | 平时用的。左边是项目，中间是对话，旁边是当前文件夹。知识库、定时任务、技能和工具。登录后，飞书的一句话可以送到这台电脑。语音在设置里。 |
| **主页** | 托盘打开。健康度，然后是 Agent、资源、模型服务、项目。扫描、诊断、确认后修复。 |

```bash
cd desktop && npm install
npm run tauri:dev:personal   # 个人版
npm run tauri:dev:team       # 团队版
```

## 架构

| Crate | 作用 |
| --- | --- |
| `agent-doctor-core` | runtime 发现、诊断模型、项目隔离、密钥脱敏、电脑操控偏好、安全门、技能 |
| `agent-doctor-computer` | 本机手：截图、AX/UIA、输入、隐私屏蔽、按应用学习的提示 |
| `agent-doctor-ocr` | 本机 OCR（macOS Vision / Windows OCR） |
| `agent-doctor-mcp` | `browser_*` 与 `screen_*` MCP 工具、Chrome CDP、混合步骤回执 |
| `agent-doctor-kernel` | 多执行面循环（文件、命令行、浏览器、电脑）与工具执行 |
| `agent-doctor-repair` | 修复 playbook、备份与回滚 |
| `agent-doctor-prompt` | 问答会话、外置 runtime 后端、MCP 接线 |
| `agent-doctor-live` / `agent-doctor-voice` | 全双工实时语音会话与本机音频 |
| `agent-doctor-cluster` / `agent-doctor-proxy` | 团队版本机 / 局域网算力；子进程 Agent CLI 的代理环境 |

详见 [crates/README.zh-CN.md](../../crates/README.zh-CN.md)。

## 和 ClawPanel 的区别

- [ClawPanel](https://github.com/qingchencloud/clawpanel) 侧重 OpenClaw + Hermes 图形化管理。
- Agent Doctor 是智能体管家：管好这台电脑上的 AI 助手，坏了修好，并让它们可靠地操作这台电脑。团队版是另一套安装包，在本机增加订阅池、本地部署和 SkillLite 沙箱。

## 团队版

团队安装包在本机增加订阅池、本地部署和 SkillLite 沙箱。沙箱只做本机隔离，不把电脑变成转发节点。见 [enterprise.md](../enterprise.md)。

## 当前状态

**尚未到 1.0** — 桌面问答和 CLI 已经能用。当前版本见 [GitHub Releases](https://github.com/EXboys/agent-doctor/releases)。

已交付：已注册 runtime 的发现与探测、`repair --apply` / 回滚、问答（项目、知识库、定时任务、技能和工具、语音、飞书发到这台电脑）、主页扫描和修复、带步后核验的本机手与 `computer-eval` 验收、浏览器 MCP 与电脑 MCP、个人版与团队版两套安装包、工作区隔离、团队版订阅池、本地部署和 SkillLite 沙箱、SSH 只读 `remote` doctor。密钥写在本机 `settings.db` 旁边的 secrets 文件里（macOS / Linux 是 `secrets.json`，Windows 是 DPAPI），不走系统钥匙串。

平台：macOS 真机验收 95 / 95；Windows / Linux 在 CI 通过 32 / 32 离线门禁；Windows 真机验收待真机执行。

桌面自动更新（国内 CDN 优先）：见 [desktop-auto-update.md](../desktop-auto-update.md)。

尚未交付：远程 SSH 修复、自动填入密钥。团队版不接外部控制面，也不做合规报告导出。详见 [ROADMAP.md](../ROADMAP.md)。

## 路线图

朝着这台电脑上的通用交互层演进，把六件事收进同一套壳：

1. **连续感知** — 说话或动手期间，持续提供变化驱动的带时间戳近帧与无障碍编号，替代「开口才截一张图」的慢回路。
2. **有边界的动作** — 开关即权限，默认后台操作，付款/删除/发送/密码等高风险动作必须确认；批量动作遇意外弹窗或前台切换立即停。
3. **步后核验** — 每步操作后核对目标应用的真实状态，不许在没生效时误报完成；每次发版以本机验收套件（`agent-doctor computer-eval`，见 [computer-eval.md](computer-eval.md)）守住通过率与误报完成率。
4. **可打断的对话** — 问答、操作屏幕、改文件、开网页、调用其他本机助手走同一轮对话；人随时可打断、暂停或接管，高频指令逐步走本地快路径。
5. **项目记忆** — 每个项目的记忆、知识库、工具和技能各自隔离不串味，把反复成功的操作沉淀为可复用的本机技能。
6. **坏了能修** — 发现本机助手的配置、密钥与网关故障，先备份、按固定步骤修复、复检并支持一键回滚。

详细里程碑见 [ROADMAP.md](../ROADMAP.md)。

## 给贡献者

改问答回合、电脑↔手机通道、配置与密钥、下载安装、官网这五条核心链路之前，先读 [core-flows.md](core-flows.md)——那里的不变量全部来自真实事故，改完按最后一节跑检查。问答页只做壳、不替 Agent 选工具，见 [product-boundary.md](product-boundary.md)。本机手的通过率和误报完成，见 [computer-eval.md](computer-eval.md)。

开发新功能或调整投入优先级之前，查看 [module-status.md](module-status.md)：各模块当前是加码、维护还是冻结，每个版本周期复盘一次。

## 许可证

MIT — 见 [LICENSE](../../LICENSE)。
