# Agent Doctor 中文说明

**在 Agent Doctor 里，跟这台电脑上的 AI 助手说话。它们坏了，也在这里修好。**

这些助手包括 OpenClaw、Hermes、DeepSeek Harness、Claude Code、Codex。平时在问答窗口跟它们说话。装了好几个时，Agent Doctor 会帮你接上模型服务，并让每个项目的记忆和技能分开。坏了就先备份，再按固定步骤修，然后复检。

默认安装包是**个人版**。团队版是另一套安装包，多了订阅池、本地部署和 SkillLite 沙箱。边界见 [product-boundary.md](product-boundary.md)。

![Agent Doctor 桌面：环境健康度、Runtime 清单与待处理建议](../screenshot-desktop.png)

## 解决什么问题

一台电脑上常常同时装着好几个 Agent：

- **OpenClaw** — 常驻助手、技能、派活
- **Hermes** — 另一套 Agent
- **DeepSeek Harness** (`dsh`) — DeepSeek 官方的那一套
- **Claude Code** — 写代码的 Agent
- **Codex CLI** — 另一套写代码的 Agent

它们各有各的安装位置、模型服务、技能和坏法。在 Agent Doctor 里，跟这台电脑上的 AI 助手说话。它们坏了，也在这里修好。接上模型、让项目分开，是为了这两件事一直能做成。

Agent Doctor 做这四件事：

1. **跟助手说话** — 在项目里问答。技能、工具、知识库都能用，也能定时再发一句。登录后，飞书的一句话可以送到这台电脑。
2. **接上** — 看清装了哪些、配置在哪，把这台电脑自己的模型服务写进去。
3. **分开** — 每个项目的记忆、工具、技能各管各的。
4. **修好** — 先备份，再按固定步骤修，然后复检。

对内仍是诊断（`doctor`）、修复（`repair`）和项目隔离（`workspace`）。团队版在这台电脑上再加订阅池、本地部署和沙箱。

## 个人版与团队版

两套安装包，应用内不切换。共同内核仍是 **doctor / repair / workspace**。

| | 个人版 | 团队版 |
|--|----------|----------|
| 安装包 | 默认 | 企业定制 |
| 入口 | 问答窗口 + CLI | 同一套桌面能力 |
| 价值 | 能说话、能接上、项目分开、坏了能修 | 订阅池、本地部署、沙箱 |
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

## 和 ClawPanel 的区别

- [ClawPanel](https://github.com/qingchencloud/clawpanel) 侧重 OpenClaw + Hermes 图形化管理。
- 在 Agent Doctor 里，跟这台电脑上的 AI 助手说话。它们坏了，也在这里修好。团队版是另一套安装包，在本机增加订阅池、本地部署和 SkillLite 沙箱。

## 团队版

团队安装包在本机增加订阅池、本地部署和 SkillLite 沙箱。沙箱只做本机隔离，不把电脑变成转发节点。见 [enterprise.md](../enterprise.md)。

## 当前状态

**尚未到 1.0** — 桌面问答和 CLI 已经能用。当前版本见 [GitHub Releases](https://github.com/EXboys/agent-doctor/releases)。

已交付：五类 runtime 发现与探测、`repair --apply` / 回滚、问答（项目、知识库、定时任务、技能和工具、语音、飞书发到这台电脑）、主页扫描和修复、个人版与团队版两套安装包、工作区隔离、Browser MCP、团队版订阅池、本地部署和 SkillLite 沙箱、SSH 只读 `remote` doctor。密钥写在本机 `settings.db` 旁边的 secrets 文件里（macOS / Linux 是 `secrets.json`，Windows 是 DPAPI），不走系统钥匙串。

桌面自动更新（国内 CDN 优先）：见 [desktop-auto-update.md](../desktop-auto-update.md)。

尚未交付：远程 SSH 修复、自动填入密钥。团队版不接外部控制面，也不做合规报告导出。详见 [ROADMAP.md](../ROADMAP.md)。

## 路线图

朝着这台电脑上的通用交互层演进，把六件事收进同一套壳：

1. **连续感知** — 说话或动手期间，持续提供变化驱动的带时间戳近帧与无障碍编号，替代「开口才截一张图」的慢回路。
2. **有边界的动作** — 开关即权限，默认后台操作，付款/删除/发送/密码等高风险动作必须确认；批量动作遇意外弹窗或前台切换立即停。
3. **步后核验** — 每步操作后核对目标应用的真实状态，不许在没生效时误报完成；每次发版以固定 48 项本机验收套件（`agent-doctor computer-eval`，见 [computer-eval.md](computer-eval.md)）守住通过率与误报完成率。
4. **可打断的对话** — 问答、操作屏幕、改文件、开网页、调用其他本机助手走同一轮对话；人随时可打断、暂停或接管，高频指令逐步走本地快路径。
5. **项目记忆** — 每个项目的记忆、知识库、工具和技能各自隔离不串味，把反复成功的操作沉淀为可复用的本机技能。
6. **坏了能修** — 发现本机助手的配置、密钥与网关故障，先备份、按固定步骤修复、复检并支持一键回滚。

详细里程碑见 [ROADMAP.md](../ROADMAP.md)。

## 常用命令

```bash
agent-doctor doctor
agent-doctor repair openclaw --apply
agent-doctor ask hermes "网关为什么连不上？"
agent-doctor workspace status
agent-doctor mcp configure codex
agent-doctor setup --url https://gateway.example.com --key ...
agent-doctor sync
```

## 给贡献者

改问答回合、电脑↔手机通道、配置与密钥、下载安装、官网这五条核心链路之前，先读 [core-flows.md](core-flows.md)——那里的不变量全部来自真实事故，改完按最后一节跑检查。问答页只做壳、不替 Agent 选工具，见 [product-boundary.md](product-boundary.md)。本机手的通过率和误报完成，见 [computer-eval.md](computer-eval.md)。
