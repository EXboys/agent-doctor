# 团队版

团队版是这个仓库里的另一套安装包（`AGENT_DOCTOR_EDITION=team`），不是别的项目的客户端。

和个人版共用 doctor、repair、workspace 和模型服务。团队版多两件事：

- **订阅池**：在这台电脑上登录 Claude、Codex，或保存 Gemini 密钥。每个号有自己的目录。
- **本地部署**：同一网络里的电脑可以一起跑本地模型。

技能默认同步 TeamUps，也可以改成自定义源。没有外部控制面、派活队列或策略下发。

边界见 [product-boundary.md](product-boundary.md) 和 [zh-CN/product-boundary.md](zh-CN/product-boundary.md)。
