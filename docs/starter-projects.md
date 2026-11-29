# 创建可运行的 Agent 项目

构建 CLI 后，用显式本地源码依赖创建项目；创建不会读取密钥或发送模型请求，也不会覆盖已有目录：

```sh
cargo build --locked --features app --bin taskloom
taskloom new my-research --template research --taskloom-path /absolute/path/to/taskloom
taskloom new my-knowledge --template knowledge --taskloom-path /absolute/path/to/taskloom
taskloom new my-approval --template approval --taskloom-path /absolute/path/to/taskloom
taskloom new my-business --template business --taskloom-path /absolute/path/to/taskloom
```

Windows 请将路径替换为实际绝对路径，如 `E:\projects\taskloom`。源代码 checkout 是必填项，避免依赖尚未发布的 crates.io 包或浮动 Git main。生成项目携带当前源码的依赖锁文件；第一次构建会记录新项目自身，之后使用 `--locked` 检查。

| 模板 | 完整流程 | 默认副作用 |
| --- | --- | --- |
| research | 导入本地资料 → 模型请求检索 → exact quote/marker校验 → 持久报告 | 仅项目状态文件 |
| knowledge | 导入/替换资料 → 不调用模型的检索 → 带来源的问答 → 归档证据验证 | 仅项目状态文件 |
| approval | 请求工具 → 精确 ticket 审批 → 独立进程 resume → 创建固定目录业务请求 | 明确审批后的本地 JSON 文件；无支付/消息 |
| business | 本次真实检索 → 归档引文报告 → 审批完整报告和目标 → 写一次 → 最终报告与写入一致 | 明确审批后的固定本地目录；复制批准状态到新目录会拒绝 |

四个模板都有 `inspect`、`trace`、`replay`，包括失败退出码、日志保存、模型/工具/审批跨度和失败阶段。`replay` 是不派发模型或工具的历史播放；不声称它是任意程序的确定性重执行。冷读取不初始化 provider，不依赖密钥或配置文件。完整状态可能包含私有内容，不应自动外发。

默认模型是零费用离线 fixture，用来确认运行时集成。真实模型必须显式配置账号、API、环境变量名、实际单价和预算，并使用新运行 ID；不得把 fixture 的成功率报告为真实模型效果。引用校验只证明引文/位置与当次检索证据一致。

每个生成项目的 README 有完整命令、审批说明、调试方法及真实模型切换步骤。示例源码见 `examples/starters/main.rs`，真实跨进程验收可执行：

```sh
python examples/starters/accept.py --cli target/debug/taskloom --work-dir target/starter-accept
```

Windows 的 CLI 路径需带 `.exe`。输出目录必须尚不存在。该命令保留四个独立生成项目、实际 Cargo.lock 和 acceptance.json，检查引用、缺证据失败定位、分进程审批、拒绝、副作用不重复，以及配置缺失时仍可只读回放；不调用云模型。business 还检查已批准状态复制到新目标目录时拒绝、不同最终报告拒绝、未实际写入拒绝，保留已知副作用，不自动重复。

可用 `--target-dir /absolute/build/path` 复用 Cargo 构建目录。验收脚本默认关闭 debug 符号和 incremental，减少临时磁盘占用。2026-11-29 的本地验收范围与生成源码/锁文件指纹见 [验收回执](acceptance/starter-projects-20261129.json)。

新增受控的 Model/Tool 边界录制/重执行和新分支入口，见 [runtime cassette](runtime-cassettes.md)。它重新经过 durable 权限/新审批/精确 cursor，没有真实模型或工具派发；原 `replay ID` 仍只是历史播放。新的验收脚本也检查四模板的 record→cassette replay→新分支→差异比较流程。

原三模板回执保持原源码身份；最终v5四模板在Windows/Linux的分进程验收和
business源码包安装结果见[本轮交付](four-area-delivery.md)及[总回执](acceptance/four-area-local-20261129.json)。
