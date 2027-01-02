# 模块状态

本文决定开发投入的优先级。代码职责和依赖关系见 [crates/README.zh-CN.md](../../crates/README.zh-CN.md)，产品边界见 [product-boundary.md](product-boundary.md)。所有状态都必须遵守这两份文档的约束；任何状态的改动都要继续通过现有检查和测试。

表中「指定」表示维护者已确定的初始状态；「默认（待确认）」表示按模块当前职责推定的状态，维护者可以调整。

## 三种状态

| 状态 | 允许 | 不允许 |
| --- | --- | --- |
| **加码** | 当前优先投入。新增通用、可复用的能力，改进性能、可靠性和体验，做有必要的重构 | 突破产品边界、破坏单向依赖分层，或借机扩大到其他模块的新功能 |
| **维护** | 修复缺陷、安全与隐私问题、兼容性适配；保持现有功能稳定；做小范围改进和必要的重构 | 主动投入大规模改版或新的功能方向；确有需要时先改为加码 |
| **冻结** | 保留现有功能，只修复缺陷、安全与隐私问题，以及系统或外部依赖变化导致的兼容问题 | 新增功能、主动重构或扩展接入范围 |

**冻结 ≠ 删除。** 冻结只改变开发优先级，不删除、不停用、不下线任何功能，也不因此修改一行模块代码。冻结模块仍然随产品发布，并继续运行 CI 测试。

### 跨模块改动

- 一个 crate 或页面包含多个功能时，先看这次改动服务哪个具体功能。专用于冻结功能的部分仍遵循冻结规则，不能通过在共享 crate 或另一个页面里实现同样的功能来绕过冻结。
- 加码模块需要在共享基础（如 `core`、`desktop/src-tauri`）或维护中的界面上做最小范围的必要改动时，可以直接做，但改动应限于支撑这项加码能力，不视为整个宿主模块升级为加码。
- 跨模块的崩溃、安全、隐私和兼容性问题，可以在任何状态的模块中修复，包括冻结模块。
- 新增 crate 或独立页面时，在同一次改动中把它登记到本文档。

## Rust workspace（16 个）

覆盖 [Cargo.toml](../../Cargo.toml) 中的全部成员：`crates/` 下 13 个，加上 `cli`、`launcher` 和 `desktop/src-tauri`。

| Crate | 状态 | 依据 | 职责 | 理由 |
| --- | --- | --- | --- | --- |
| [agent-doctor-computer](../../crates/agent-doctor-computer) | **加码** | 指定 | 本机电脑操控：截屏、无障碍控件、键鼠输入、隐私屏蔽、急停与桌面上下文 | 通用电脑交互的核心能力 |
| [agent-doctor-kernel](../../crates/agent-doctor-kernel) | **加码** | 指定 | Agent 主循环、模型客户端、工具执行、本地即时指令与安全门 | computer 的支撑链，决定各执行面能否通用复用 |
| [agent-doctor-mcp](../../crates/agent-doctor-mcp) | **加码** | 指定 | 浏览器与电脑操作工具、Chrome 会话、外部 Agent 接入 | computer 的支撑链，把电脑能力提供给各类 Agent |
| [agent-doctor-prompt](../../crates/agent-doctor-prompt) | **加码** | 指定 | 问答会话调度、流式事件、内置与外置 runtime、MCP 接线 | computer 的支撑链，连接用户对话与工具执行 |
| [agent-doctor-cluster](../../crates/agent-doctor-cluster) | **冻结** | 指定 | 团队版本机与局域网算力编排（Exo / MLX、llama.cpp 等） | 默认只修不加，等待解冻信号 |
| [agent-doctor-voice](../../crates/agent-doctor-voice) | **冻结** | 指定 | 本机语音识别、语音合成与音频处理 | 默认只修不加，等待解冻信号 |
| [agent-doctor-core](../../crates/agent-doctor-core) | **维护** | 默认（待确认） | 共享基础：runtime 发现、诊断模型、项目隔离、存储、脱敏、技能与版本门控 | 几乎所有模块依赖它，以稳定为先；其中服务于 computer 的部分按跨模块规则跟进，诊断部分遵循 diagnose 冻结 |
| [agent-doctor-ocr](../../crates/agent-doctor-ocr) | **维护** | 默认（待确认） | 本机图片文字识别，为电脑操控补充文字和坐标 | computer 的直接依赖；识别能力本身较稳定，computer 需要时做必要的小改动 |
| [agent-doctor-exec-host](../../crates/agent-doctor-exec-host) | **维护** | 默认（待确认） | 在独立进程中运行问答回合，持久化并重放事件，使任务在界面重启后继续 | 承载 prompt 的执行；以可靠运行为先，prompt 新增能力需要传递数据或事件时可同步调整 |
| [agent-doctor-repair](../../crates/agent-doctor-repair) | **维护** | 默认（待确认） | 修复流程、备份、恢复、复检与深度诊断编排 | 安全修复和回滚是产品基本能力，需要保持可用；其中的诊断与深度诊断功能遵循 diagnose 冻结 |
| [agent-doctor-live](../../crates/agent-doctor-live) | **冻结** | 默认（待确认） | 全双工实时语音会话、打断、语音供应商适配与语音任务转交 | 主要服务于实时语音，随 voice 一起冻结；普通文字对话的任务进度不受影响 |
| [agent-doctor-proxy](../../crates/agent-doctor-proxy) | **维护** | 默认（待确认） | 探测并生成子进程 CLI 所需的代理与证书环境变量 | core 和其他模块的网络连接基础，职责单一，保持稳定即可 |
| [agent-doctor-release](../../crates/agent-doctor-release) | **维护** | 默认（待确认） | 不可变发布版本、`current.json` 与旧版本清理 | 更新机制，优先保证不会损坏用户安装 |
| [agent-doctor（cli）](../../cli) | **维护** | 默认（待确认） | 命令行入口：诊断、安装、修复、问答、MCP 配置与验收命令 | 复用共享 crate 的次要入口；具体子命令遵循对应功能的状态 |
| [agent-doctor-launcher](../../launcher) | **维护** | 默认（待确认） | 启动桌面端、监督启动状态、失败时回滚 | 启动与回滚路径，优先保证稳定 |
| [agent-doctor-desktop（desktop/src-tauri）](../../desktop/src-tauri) | **维护** | 默认（待确认） | Tauri 宿主：窗口、托盘、系统权限、桌面命令与各 crate 的组装 | 默认维护；各窗口和命令遵循下表对应界面模块的状态，包括为 computer 增加的必要接线 |

## 桌面界面与产品模块

以下路径除特别注明外，均相对于 `desktop/src/`。同一功能出现在首页、问答页或独立窗口中时，状态相同。

| 模块 | 状态 | 依据 | 主要位置与职责 | 理由 |
| --- | --- | --- | --- | --- |
| **chat** 问答 | **维护** | 指定 | `chat.html`、`chat/`、`chat*.ts`：项目、对话、附件、确认卡片与停止 | 日常主入口，保持问答页只做壳；为加码能力提供必要的展示和操作入口 |
| **island** 灵动岛 | **维护** | 指定 | `island.html`、`island/`：紧凑显示任务进度、审批、停止和电脑操作状态 | 现有任务展示入口 |
| **dock** | **维护** | 指定 | `dock.html`、`toolbox-overlay.html`、`dock/`：桌面快捷入口、文件拖放与工具箱浮层 | 现有桌面快捷入口，工具箱浮层属于 dock |
| **cluster** 本机算力 | **冻结** | 指定 | `llama-board.html`、`llama-board.ts`、`llama-models.ts`、`wiring/cluster.ts` | cluster 的界面 |
| **voice** 语音 | **冻结** | 指定 | `chat/voice/`、`chat/hosted/`、`chat/live-tasks.ts`、`live-access.ts`、`live-copy.ts`、`live-task-line.ts`、`chat/schedule/voice-workspace.ts` 及语音设置 | 语音输入、朗读和实时通话。`chat/live-runs.ts` 是通用任务进度，不属于语音 |
| **diagnose** 诊断 | **冻结** | 指定 | `diagnose.html`、`diagnose/`、`diagnose-flow.ts`、`diagnose-window.ts`、`agents-diagnose.ts`，以及其他窗口中的诊断功能 | 诊断流程只修不加 |
| **resources** 技能 / 工具 | **冻结** | 指定 | `resources.html`、`resources*.ts`、`skill-*.ts`、`ask-resources.ts`、`chat/resources-page.ts` | 技能、工具、浏览器和技能市场的管理界面；不妨碍 Agent 本身使用工具，也不妨碍 mcp 加码 |
| 电脑操控与桌面上下文的桌面接线 | **加码** | 默认（待确认） | `ipc/computer.ts`、`ipc/desktop-context.ts`、`chat/computer-*.ts`、`chat/desktop-context-settings.ts`，以及 `desktop/src-tauri/src/` 中的电脑操作覆盖层、急停和桌面上下文托盘入口 | computer 直接面对用户的必要界面 |
| 截图 | **维护** | 默认（待确认） | `screenshot.html`、`screenshot-overlay.ts`、`chat/screenshot.ts`：用户框选截图并作为附件 | 独立的用户截图功能；computer 需要时按跨模块规则调整 |
| 首页、Agent 管理与修复 | **维护** | 默认（待确认） | `index.html`、`main.ts`、`home-hero.ts`、`agents-*.ts`（诊断部分除外）、`repair-*.ts`：健康概览、Agent 安装与管理、修复预览和回滚 | 托盘打开的主页；其中诊断功能仍为冻结 |
| 模型服务与团队接线 | **维护** | 默认（待确认） | `wiring-*.ts`、`wiring/`（cluster 除外）、`provider-*.ts`：个人模型服务、团队订阅池与用量 | 用户接入模型的基础配置 |
| 项目管理 | **维护** | 默认（待确认） | `workspace-ui.ts`：本机与远程项目 | 项目隔离的管理入口 |
| 知识库 | **维护** | 默认（待确认） | `chat/knowledge-*.ts`、`chat/wiki-*.ts` | 问答页内的现有功能 |
| 定时任务与主动任务 | **维护** | 默认（待确认） | `chat/schedule/`（`voice-workspace.ts` 除外）、`chat/proactive/` | 问答页内的现有功能 |
| 手机与飞书通道 | **维护** | 默认（待确认） | `boot/phone-channel.ts`、`chat/phone-*.ts`、`chat/channel-*.ts` | 现有的跨设备消息通道 |
| 设置、首次使用、账户与更新 | **维护** | 默认（待确认） | `chat/settings-*.ts`、`first-run*.ts`、`chat/account-bar.ts`、`ipc/teamups.ts`、`updater.ts` | 基础使用流程；其中专门管理某个冻结功能的设置项遵循该功能的状态 |
| 托盘与共享界面基础 | **维护** | 默认（待确认） | `desktop/src-tauri/src/tray.rs`、`boot/`（手机通道除外）、`window-chrome.*`、`theme*`、`i18n/`、`ipc/`、`styles/` | 多个窗口共用；共享部分的改动按实际服务的功能判断 |

## 解冻信号

出现下列任一对应信号时，可以考虑把该模块解冻。解冻前由维护者确认，并先在本文档中更新状态和理由。通常先改为 **维护**，只开放当前需要的那部分；需要持续投入时再改为 **加码**。

| 模块 | 解冻信号 |
| --- | --- |
| **cluster** | 团队客户提出明确的本地部署或多机算力需求，或有实际交付因此受阻；现有后端无法满足且不只是一次故障修复 |
| **voice / live** | 多个用户反复主动使用语音或提出同类新需求；或语音成为通用电脑交互的主要入口，现有能力限制了这一体验 |
| **diagnose** | 新接入的 Agent runtime 需要诊断支持；或多个用户遇到同一类故障，而现有诊断或问答中的诊断能力都无法定位，需要新增诊断流程 |
| **resources** | 多个用户反复反馈现有技能或工具管理阻碍使用；或加码中的 MCP、computer 能力需要新的工具管理界面才能交付 |
| 以上任意模块 | 外部系统、供应商或协议发生重大变化，必须新增能力才能继续提供该功能（超出普通兼容修复的范围） |

## 每个版本周期的复盘

以同一个版本号为一个周期（例如 `0.1.103` 及其 beta）。在该周期发布正式版之前完成一次复盘，见 [release.md](../release.md)；同一周期内的后续 beta 不必重复。若一个周期还没有发布正式版就要进入下一个版本号，则在进入前完成复盘。周期中途出现明确的解冻信号时，也可以随时调整。

- [ ] 对照 `Cargo.toml` 的 workspace 成员和 `desktop/` 的页面入口，确认所有模块都已登记，没有漏掉新增模块或残留已移除模块。
- [ ] 查看本周期的改动：冻结模块是否只有修复和兼容性改动，维护模块是否出现了大型新功能。
- [ ] 查看用户反馈、实际使用情况和团队需求，对照上面的解冻信号逐个检查冻结模块。
- [ ] 检查加码模块是否仍然带来通用、可复用的价值；相关能力已经稳定时，转为维护。
- [ ] 更新上面的表格状态和理由，确认待确认的默认项，并覆盖更新下面的最近复盘记录。无需另建记录文件。

最近复盘：2027-01-02，`0.1.103` 周期初版建立；标记为「默认（待确认）」的项目等待维护者确认。
