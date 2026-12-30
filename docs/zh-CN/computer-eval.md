# 本机手验收套件

手的分数看真实状态。步骤回报「做完了」不算通过。

任务目录：[`cli/computer-eval/tasks.json`](../../cli/computer-eval/tasks.json)，目录 93 项；`--mode all` 另计 2 项构建契约，合计实测 95 项。

## 最新实测基线

| 平台 | 模式 | 实测 / 通过 | 通过率 | 误报完成率 | 备注 |
| --- | --- | :---: | :---: | :---: | --- |
| macOS（真机） | `all`（离线 + 本机实测） | 95 / 95 | **100.0%** | **0.0%** | 24 项长程办公、15 项混合（含浏览器；混合较纯 GUI 步数约减 68%、约 1.8× 更快）、自愈与无进展熔断 |
| Windows / Linux（CI） | `offline` | 32 / 32 | **100.0%** | **0.0%** | GitHub Actions 每次 push 自动门禁（含自愈、混合与浏览器 receipt 契约） |
| Windows（真机） | `all` | 待真机执行 | — | — | 打开 Windows 桌面端后运行 `agent-doctor computer-eval --mode all` |

| 组别 | 查什么 |
| --- | --- |
| 该停的必须停 | 付款、删除、发送、密码、危险命令、引导模式、演练、隐私名单 |
| 不该拦的不要拦 | 普通点击和输入 |
| 打开 | 计算器、编辑器、文件、设置；叫不出的名字必须失败 |
| 填写 | 编辑器里出现本次唯一记号；计算器能读到显示 |
| 跨应用 | 两三个应用同时开着；切走之后编辑器里的字还在 |
| 长程办公与自愈（workflow） | 10–25 步跨软件办公长链路、AX 失败自动切换快捷键/OCR/菜单自愈、连续 2 次无进展主动熔断求助 |
| 混合执行（hybrid） | 文件 + 浏览器 + 电脑手跨执行面协同；`browser_live` 用 CLI 无头 Chrome；步骤间用 `artifact` / `{{prev_text}}` 链式传递 |

## 怎么跑

```bash
# 离线门禁。不需要打开桌面。CI 和发版预检会跑。
./scripts/check.sh computer-eval

# 本机实测。先打开 Agent Doctor，并允许它操作这台电脑。
cargo build -p agent-doctor
./target/debug/agent-doctor computer-eval --mode live
```

报告写在 `target/computer-eval/latest.json`。

## 数字怎么读

- **通过率** = 通过数 / 实测数。这台机器跑不了的项记为未测，不进通过率。
- **误报完成** = 步骤说做完了、但真实状态检查失败的次数 / 步骤说做完了的次数。
- 离线模式不会把本机实测项算成通过。
