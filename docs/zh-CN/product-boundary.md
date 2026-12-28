# 产品边界：个人版 vs 团队版

**在 Agent Doctor 里，跟这台电脑上的 AI 助手说话。它们坏了，也在这里修好。**

Agent Doctor 是同一套代码、共用运维内核。**个人**与**团队**以**两套安装包（edition）**分发，应用内不再互切。

构建时设置 `AGENT_DOCTOR_EDITION=personal|team`（默认 `personal`）。

## 这个仓库只做 Agent Doctor 客户端（写死）

客户端跟 Agent Doctor 绑定。技能市场、解决方案、消息队列都是 Agent Doctor 自己的能力，在这个客户端里完成。

SkillLite 在这个仓库里只有沙箱，不接入 SkillLite 的 agent。对话用的是 Agent Doctor 自己的 agent。个人版和团队版都可以开关沙箱（默认关闭）：个人版用这台电脑自己的登录，团队版用订阅池里选中的号并走出口代理。沙箱只做本机隔离，打开也不会把这台电脑变成转发节点。

其他项目以后通过 Agent Doctor 的 API 平台对接。对接代码放在那个平台，不放进这个开源仓库。这里不再为另一个项目加客户端、技能源、解决方案通道或消息队列。

## 用户是小白（写死）

桌面里看到的人，默认是第一次用 Agent 的小白：不看终端，不认识 MCP、路径、协议和命令。

功能设计和界面文案都按这个人来，不能按会读日志的人来。

1. 一句话说清「这是什么问题」，用他能对上的词（项目、工具、连不上、要填密钥）。
2. 按钮写这次点击之后他能看到的变化，例如「放到当前项目」。做不到的事不要写成「修复」。
3. 点完以后，就在他点的那一块写出结果。问题还在时，用一句人话说明为什么还在、下一步点哪里。
4. 命令、文件路径、英文报错不能当唯一说明。可以藏在「详情」里。

聊天里的报错按 [chat-experience.md](chat-experience.md) 排查。不为一句报错加一条专用规则。

## 问答页是壳（写死）

问答页把人的话交给 Agent，并把过程和结果画出来。判断这一句要做什么、用哪个工具、要不要操作电脑，留给 Agent 自己。

壳负责这些：

1. 项目、对话、附件、确认卡片、停止。
2. 权限开关。用户打开「操作这台电脑」后，这一轮把电脑工具交给模型，由模型决定用不用。
3. 把用户已经允许的工具接上，并把工具结果画在对应的那一步上。

壳不要在发送前替 Agent 做判断：

1. 不要用关键词、应用名单、动词表，决定这一句该不该挂某个工具。
2. 不要在主模型前面再加一层分类请求，专门猜意图。
3. 不要因为壳觉得「这是提问 / 这是看文件」就把 Agent 本来能用的能力拿掉。

例子：曾经用关键词判断哪些句子要用 computer use。没命中的句子，模型拿不到电脑工具，能力被壳挡住了。现在开关打开后，工具每轮都在，由模型判断。

## 共同内核

| 能力 | 含义 |
|------|------|
| **doctor** | 发现 runtime、探测配置/网关漂移、解释故障 |
| **repair** | 备份 → 类型化 playbook 修复 → 复检 → 审计（运维修好，不是「切换管家」） |
| **workspace** | 项目隔离，避免记忆 / MCP / Skill 串味 |

## 个人版

| | |
|--|--|
| **安装包** | `AGENT_DOCTOR_EDITION=personal`（默认） |
| **入口** | Agent Doctor 桌面 + CLI |
| **接线** | 仅个人 Provider（无团队订阅池） |
| **价值** | 坏了能查、能修、项目不串味 |
| **内置服务** | 「官方」会员可以展示判断服务是否可用所需的剩余 Token 和有效期 |
| **不做** | 不做多服务商中转市场，也不做通用用量分析看板，也不做本地部署 |

个人 Provider = 接线 endpoint + key + model，验证后写入 runtime，并修好 schema/网关。**服务商 URL/模型模板**（DeepSeek、OpenRouter 等）可以保留，那是填表便利。

## 团队版（企业定制）

| | |
|--|--|
| **安装包** | `AGENT_DOCTOR_EDITION=team` |
| **入口** | 企业定制桌面 + CLI |
| **接线** | 和个人版同一套模型服务，另外有订阅池 |
| **价值** | 本机多账号订阅池，以及同一网络里的电脑一起跑模型 |
| **增量** | 订阅池（Claude / Codex / Gemini 密钥）；本地部署；SkillLite 沙箱 |

订阅池、本地部署和 SkillLite 沙箱都在这个仓库里。沙箱只做本机隔离，不把电脑变成转发节点。团队版跟 Agent Doctor 绑定，转发节点和其他项目的对接留到 API 平台。

## 接线流水线（edition 内）

LLM 接线仍走 **`apply_mode_switch`**：解析凭证 → 写 overlay → 投影各 runtime → effector → LLM probe。edition 门控会拒绝另一条通路。

## 桌面打包

```bash
cd desktop
npm run tauri:build:personal   # 个人版 — com.agentdoctor.app → desktop/
npm run tauri:build:team       # 企业团队版 — com.agentdoctor.team → desktop-team/
```

两套包使用不同 bundle id 与更新通道，互不抢更新。详见 [desktop-auto-update.md](../desktop-auto-update.md)。
