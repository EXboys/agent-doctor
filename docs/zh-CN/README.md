# Agent Doctor 中文说明

**Agent Doctor** 在本机跟 Agent 对话，也能诊断、修复并隔离这些 runtime（OpenClaw、Hermes、DeepSeek Harness、Claude Code、Codex 等）。

默认安装包是**个人版**。团队版是另一套安装包，多了订阅池、本地部署和 SkillLite 沙箱。边界见 [product-boundary.md](product-boundary.md)。

![Agent Doctor 桌面：环境健康度、Runtime 清单与待处理建议](../screenshot-desktop.png)

## 解决什么问题

同一个人可能同时安装：

- **OpenClaw** — 常驻助手、Skill、派活
- **Hermes** — 另一套 Agent 运行时
- **DeepSeek Harness** (`dsh`) — DeepSeek 官方 harness
- **Claude Code** — IDE/终端里的 coding agent
- **Codex CLI** — OpenAI coding agent

各自安装路径、配置、模型服务、Skill/MCP 和失败模式都不同。Agent 坏了时，需要快速判断是安装损坏、配置漂移、环境变量冲突，还是模型服务没配好。

Agent Doctor 提供：

1. **对话** — 在项目里问答，能用技能、工具、知识库，也能定时再发一句
2. **发现** — 装了哪些、版本、配置在哪
3. **诊断** — `doctor` 检查安装、配置、网关与密钥来源
4. **修复** — 备份后按 playbook 修好
5. **隔离** — `workspace` 让项目的记忆、工具、技能各管各的
6. **（团队）订阅池** — 在这台电脑上管理 Claude、Codex、Gemini 账号，也可以一起跑本地模型

## 个人版与团队版

两套安装包，应用内不切换。共同内核仍是 **doctor / repair / workspace**。

| | 个人版 | 团队版 |
|--|----------|----------|
| 安装包 | 默认 | 企业定制 |
| 入口 | 问答窗口 + CLI | 同一套桌面能力 |
| 价值 | 能对话、坏了能查能修、项目不串味 | 订阅池、本地部署、沙箱 |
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
- Agent Doctor 是本机上的对话，加上跨 runtime 的诊断、备份、修复和项目隔离。团队版是另一套安装包，在本机增加订阅池、本地部署和 SkillLite 沙箱。

## 团队版

团队安装包在本机增加订阅池、本地部署和 SkillLite 沙箱。沙箱只做本机隔离，不把电脑变成转发节点。见 [enterprise.md](../enterprise.md)。

## 当前状态

**尚未到 1.0** — 桌面问答和 CLI 已经能用。当前版本见 [GitHub Releases](https://github.com/EXboys/agent-doctor/releases)。

已交付：五类 runtime 发现与探测、`repair --apply` / 回滚、问答（项目、知识库、定时任务、技能和工具、语音、飞书发到这台电脑）、主页扫描和修复、个人版与团队版两套安装包、工作区隔离、Browser MCP、团队版订阅池、本地部署和 SkillLite 沙箱、SSH 只读 `remote` doctor。密钥写在本机 `settings.db` 旁边的 secrets 文件里（macOS / Linux 是 `secrets.json`，Windows 是 DPAPI），不走系统钥匙串。

桌面自动更新（国内 CDN 优先）：见 [desktop-auto-update.md](../desktop-auto-update.md)。

尚未交付：合规报告导出、远程 SSH 修复、自动填入密钥。详见 [ROADMAP.md](../ROADMAP.md)。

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

改问答回合、电脑↔手机通道、配置与密钥、下载安装、官网这五条核心链路之前，先读 [core-flows.md](core-flows.md)——那里的不变量全部来自真实事故，改完按最后一节跑检查。
