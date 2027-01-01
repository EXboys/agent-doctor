# `crates/` 架构总览

[English](README.md) | 简体中文

本目录存放 Agent Doctor 的 11 个 Rust workspace crates，供 `cli/` 和 `desktop/src-tauri/` 共同复用。

各 crate 的详细说明写在各自的 `src/lib.rs` 顶部 `//!` 文档注释中，避免多份独立 README 与源码脱节。

## 依赖分层

```
cli / desktop (Tauri)
  ├── agent-doctor-prompt   (→ core, repair, kernel, mcp)
  │     └── agent-doctor-repair   (→ core, kernel)
  │           └── agent-doctor-kernel (→ core, mcp)
  │                 └── agent-doctor-mcp   (→ core)
  ├── agent-doctor-computer (→ core, ocr)
  ├── agent-doctor-live     (→ core, voice)
  └── agent-doctor-cluster  (→ core)
        └── agent-doctor-core (→ proxy)
              ├── agent-doctor-proxy (独立叶子)
              ├── agent-doctor-voice (独立叶子)
              └── agent-doctor-ocr   (独立叶子)
```

## Crate 职责与边界

| Crate | 管什么 | 不管什么 | 内部依赖 |
| --- | --- | --- | --- |
| `agent-doctor-core` | 运行时发现、doctor 诊断模型、项目工作区隔离、密钥脱敏、电脑偏好与六段计时、安装/更新与 edition 门控 | 不直接跑 Tauri UI，不实现具体修复 playbook 或桌面键鼠操作 | `proxy` |
| `agent-doctor-computer` | 桌面端「电脑手」：截屏、变化帧缓存（`watch`）、AX/UIA 控件与 `window_id` 精确目标绑定、输入派发、隐私屏蔽与 `generation` 急停 | 不依赖 Tauri（宿主覆盖层与快捷键经 `Hooks` 注入），不做大模型规划 | `core`, `ocr` |
| `agent-doctor-live` | 供应商无关的全双工实时语音状态机、AEC 感知打断、屏幕变化帧发送契约、豆包 / Gemini Live 适配器与语音任务转交定义 | 不直接采集麦克风硬件，不持有桌面聊天窗口状态 | `core`, `voice` |
| `agent-doctor-mcp` | 浏览器与电脑操作 MCP 工具定义与 stdio 服务端、Chrome CDP 会话管理、`@eN` / `window_id` 目标解析及本机 `computer.sock` / pipe 客户端 | 不在自身进程里直接调用系统录屏或键鼠 API（统一交由已运行的桌面端执行） | `core` |
| `agent-doctor-kernel` | 通用多执行面 Agent 内核（`official_agent` 主循环、`instant` 即时本地指令、`safety_gate`）、LLM 流式/非流式客户端与工具定义（`llm`）、文件/浏览器/桌面工具执行器（`tools`）及 `browser_tools_gate` | 不包含具体修复 playbook、备份回滚流程或桌面前端视图 | `core`, `mcp` |
| `agent-doctor-repair` | 修复 playbook、备份与恢复、修复规划器及深度诊断编排（为兼容保留 `official_agent` 等转发） | 不持有通用执行内核实现，不直接绑定前端页面 | `core`, `kernel` |
| `agent-doctor-prompt` | Ask / 对话会话调度、流式事件、热会话保活、外置 runtime（Claude/Codex 等）与内置 `doctor` 后端、按开关自动接线 MCP | 不在发送前用关键词或分类器裁剪模型工具（遵循 Ask 壳边界） | `core`, `kernel`, `repair`, `mcp` |
| `agent-doctor-cluster` | 多机局域网 / 本机算力编排（Exo / MLX、LAN 扫描、团队版 `local-cluster` 接入） | 不用于个人版，不负责通用对话编排 | `core` |
| `agent-doctor-proxy` | 探测并生成子进程 CLI 所需的代理与证书环境变量计划（显式配置 → 继承 → login shell → 系统代理） | 不运行代理服务器，不转发流量，不读取用户 API Key | 无 |
| `agent-doctor-voice` | 本机音频与语音能力（macOS / Windows 系统语音识别、合成、全双工音频流与回声消除状态） | 不绑定云端实时对话协议或聊天业务 | 无 |
| `agent-doctor-ocr` | 本机图片文字识别（macOS Vision / Windows OCR），为纯文本模型和自绘应用控件补充文字坐标 | 不联网上传图片，不做远程视觉大模型推理 | 无 |

## 上下文与经验三层沉淀边界

轻量桌面上下文、`app_hints.rs`（`agent-doctor-computer`）与 `core/skills`（`agent-doctor-core`）分别服务于不同生命周期的问题，职责严格分离：

| 维度 | 轻量桌面上下文 | Hint 沉淀（`app_hints.rs`） | Skills 沉淀（`core/skills`） |
| --- | --- | --- | --- |
| 回答的问题 | 用户现在和刚才在看什么？（现场事实） | 这个软件怎么操作才稳？（操作手感） | 这类任务按什么套路做？（复用流程） |
| 存的是什么 | 窗口标题、无障碍树纯文本、报错/页面内容 | `sparse_ax` 标记、有效快捷键/菜单、避坑项 `avoid`、高频操作序列 | 参数化、可命名、用户可见可复用的完整 SOP |
| 触发来源 | 被动感知（用户切窗口、看页面、遇报错） | Agent 执行电脑控制时的成功/失败反馈 | 同一类多步流程成功 ≥3 次后提炼，或用户显式保存 |
| 生命周期 | 极短（1–2 小时滚动过期），用完即焚 | 长期隐式缓存，按 App 聚合、自我修正 | 长期显式资产，跨会话反复调用 |
| 核心价值 | 免去用户截屏、复制报错、解释背景 | 减少点歪、少重试、自动决定要不要并行 OCR | 让重复工作一次跑通、以后直接复利 |

## 维护约定

- 新增或调整 crate 职责、内部依赖时，同步更新本表、`README.md` 与对应 `src/lib.rs` 顶部 `//!` 注释。
- 保持依赖单向向下，禁止引入跨层循环依赖；任何桌面 UI 细节不要下沉进 `crates/`。
