# 团队版

团队版是这个仓库里的另一套安装包（`AGENT_DOCTOR_EDITION=team`），不是别的项目的客户端。

和个人版共用 doctor、repair、workspace 和模型服务。团队版再加这些：

- **订阅池**：在这台电脑上登录 Claude、Codex，或保存 Gemini 密钥。每个号有自己的目录。
- **本地部署**：同一网络里的电脑可以一起跑本地模型。
- **SkillLite 沙箱**：只要沙箱，不接 SkillLite 的 agent。开启后，Claude Code 和 Codex 在沙箱里打开当前项目；个人版用这台电脑自己的登录，团队版用订阅池里选中的号并走出口代理。只做本机隔离，不会把电脑变成转发节点。

技能市场、解决方案和消息队列都属于 Agent Doctor。其他项目以后通过 API 平台对接，不在这个仓库里再加一套绑定。

边界见 [product-boundary.md](product-boundary.md) 和 [zh-CN/product-boundary.md](zh-CN/product-boundary.md)。
