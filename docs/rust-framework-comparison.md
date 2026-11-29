# Rust 框架的可复现对照

本工具将 **真实框架的 Agent 控制流** 与共享评测设施分开。Rig、Swiftide、
ADK-Rust 和 Taskloom 各自调用原生模型适配器、解析工具调用并推进循环；Python
只提供同一模型入口、只读乘法工具、请求/工具/时间上限、结果评分与原始请求记录。
共享上限不能算作被测框架的原生预算、审批或崩溃恢复能力。

## 冻结对象

| 框架 | 使用的源码 |
| --- | --- |
| Rig | [0xPlaygrounds/rig@8b9337d](https://github.com/0xPlaygrounds/rig/tree/8b9337da6e05b42fd7db022f0d5711094d80bc5e)，0.47.1 |
| Swiftide | [bosun-ai/swiftide@f556e2a](https://github.com/bosun-ai/swiftide/tree/f556e2ac1e706b1c5dec41b304abce99556183d4)，0.34.0 |
| ADK-Rust | [zavora-ai/adk-rust@908dbaf](https://github.com/zavora-ai/adk-rust/tree/908dbafecc833ca0877dd652922328ee0800c467)，未发布 3.0 候选版；不是 Google 官方 Rust SDK |
| Taskloom | 回执记录当前 Git commit、实际 `src` 内容 hash、Cargo manifest 和编译产物 hash |

独立生成的 Cargo 工程不参与 Taskloom 的依赖解析，不提高本库的 Rust 1.86
要求。对照工程使用 Rust 1.99；第一次运行会下载指定 SHA 的公开源码和依赖。
下载回执绑定归档 SHA256、解压源码树；已有目录缺少回执或内容被修改时拒绝复用。
每次构建的 Cargo.lock 和生成 manifest 均保存到 `build-inputs/框架/`，hash
进入结果；重跑时可用 `--lock-root 旧输出/build-inputs` 强制 `--locked`。
每次 run 保存 `source-snapshot` 与逐文件 manifest，Taskloom 和 adapter 实际
从快照编译。快照只收集 Git tracked/untracked 且未被 ignore 的公开构建文件，
不递归收集被忽略的 live 配置；该边界有临时 Git 仓库回归。

Swiftide 的 crate-local README 是指向同一仓库根 README 的内部链接。提取器
从固定原归档解析其 regular 文件内容并物化，记录路径、目标、内容 hash；
拒绝绝对/越界/循环链接，不读取宿主链接目标，且物化内容计入提取总上限。
这恢复原版构建输入，没有修改上游 Rust 运行时代码。

## 先跑协议与工具控制

```powershell
python examples/benchmarks/rust_compare.py `
  --source-root D:\taskloom-evaluation\sources `
  --target-dir D:\taskloom-evaluation\build `
  --output D:\taskloom-evaluation\fixture-1
```

Linux 使用普通绝对路径并去掉 PowerShell 的换行符即可。源码/构建目录可重用，
输出目录必须是新目录，以保留失败与后续修复结果。

固定五题包含英文、中文、负数、零及两步乘法。要求最终整数正确，且确实执行
每一步工具；允许乘法因子交换，原始参数和 `exact_parameter_match` 仍保留。
每题最多 3 个模型请求、4 次工具执行、256 输出 tokens、60 秒；使用温度 0、
同一系统指令/用户问题/工具 schema。纯文本与单纯的 text content blocks
允许等价编码，附加指令、变化的 schema 或模型均拒绝。

fixture 预先知道下一步响应，因此只证明原生协议接入与工具往返，**不证明模型
完成任务的能力，不据此比较模型正确率或框架速度**。

Windows 的额外构建配置会进入回执：关闭 debug/incremental；为避开长 Cargo
cache 路径下 aws-lc 的头文件问题，仅评测子进程设置
`AWS_LC_SYS_NO_JITTER_ENTROPY=1`。ADK adapter 显式使用非流式模式和 16 MiB
运行线程栈；这些适配差异属于结果解释的一部分。

## 再跑真实模型

复用已有配置文件中的 `provider.base_url`、`provider.key_env`、`model`。
密钥仅放进运行该命令的进程环境，不写入配置、源码或回执。

```powershell
python examples/benchmarks/rust_compare.py `
  --source-root D:\taskloom-evaluation\sources `
  --target-dir D:\taskloom-evaluation\build `
  --output D:\taskloom-evaluation\live-1 `
  --frameworks rig adk taskloom `
  --live-config path\to\reviewed-config.json `
  --subscription-only --disable-thinking
```

真实请求默认关闭。`--subscription-only` 表示操作者明确选择既有套餐账号；
工具不能代替厂商查询套餐剩余额度或账单。三框架最多 45 次请求，四框架最多
60 次。relay 在上游派发前保存预留记录，不自动重试，不跟随重定向，也不使用
系统代理；超时或丢失响应保留为 `outcome_unknown`。真实密钥不进入原生
adapter 子进程；adapter 只持有随机本机评测凭证。

`--disable-thinking` 为所有框架应用相同且显式的宿主变换
`enable_thinking:false`，记录原始及实际转发 body/hash；它不是各框架的原生
参数支持证据。不设置时保留原样。真实结果与 fixture 分别写入新目录。

`summary.json` 汇总通过/失败、请求数、工具数、用量、端到端时间、源码与二进制
身份；每题 `wire.json` 保存原始请求、响应、实际工具结果和拒绝原因。
失败、用量缺失、服务模型身份变化、未真实调用模型均不能计为通过。
耗时包含进程启动和评测设施开销，不能当纯框架性能基准。

## 已观察到的结果与边界

2026-11-29 本机实际执行：

| 范围 | 状态 | 证据含义 |
| --- | --- | --- |
| Windows / Rig 原生 Agent | fixture 5/5 | 真实 Rig 模型请求及一/两步工具循环 |
| Windows / ADK-Rust 原生 Agent | fixture 5/5 | 使用显式非流式配置及增大线程栈 |
| Windows / Taskloom 原生 Agent | fixture 5/5 | 同一任务、工具和外部评测上限 |
| Windows / Swiftide 指定 SHA | 构建失败，已记录 | `swiftide-core/src/node.rs` 无条件导入 Unix `OsStrExt`；未修改上游源码掩盖平台边界 |
| Linux / WSL / Swiftide | fixture 5/5 | 原版 native Agent、相同用户问题与工具；只物化固定归档的内部 README 链接 |

真实模型使用用户已有阿里云套餐的 `qwen3.8-max`，统一显式关闭 thinking。
下表的每个分母均为上述同一组 **5 道算术题**，不是通用 Agent 能力评测：

| 框架 | 平台 / Rust | 实际通过 | 上游请求 | 工具执行 | 已报告输入/输出 tokens |
| --- | --- | --- | --- | --- | --- |
| Rig | Windows / 1.99 | 5/5 | 11 | 6 | 4536 / 238 |
| ADK-Rust | Windows / 1.99 | 5/5 | 11 | 6 | 4536 / 238 |
| Taskloom 最终源码快照 | Windows / 1.99 | 5/5 | 11 | 6 | 4598 / 238 |
| Swiftide | Linux / WSL / 1.99 | 5/5 | 11 | 6 | 4580 / 238 |

初轮三家用了 33 次，Taskloom 最终源码快照另复验 11 次，Swiftide 另 11 次，
合计 **55 次真实上游请求**，已报告用量均非未知。套餐剩余调用量/账单未查询，
不虚构美元成本。Taskloom 初轮脏工作区只记录了 hash，最后复验使用完整保存的
源码快照及锁文件，旧结果仍保留。

模型/温度/输出上限、系统/用户指令、工具名和 schema 经实际 wire 核对。框架
生成的请求 envelope 不完全相同：Swiftide 使用 `strict:true`、
`parallel_tool_calls:false`，ADK 的并行提示为 true，其他字段以原始请求为准。
这些差异和不同 OS 都保留；输入 tokens 有小幅差异。这不是四家同 OS 性能实验，
不能横排毫秒耗时，也不能由 5 道题都通过推导谁总体更强。

## 原生治理控制单独验收

```powershell
python examples/benchmarks/rust_governance.py `
  --source-root D:\taskloom-evaluation\sources `
  --target-dir D:\taskloom-evaluation\build `
  --output D:\taskloom-evaluation\governance-1 `
  --frameworks rig adk taskloom
```

治理组不调用云模型，不同框架使用各自原生 API 和原生测试，因此
`same_workload:false`，不能将测试数量视为可靠性排名。回执分
`verified`、`failed`、`unsupported`、`not_run`；0 项测试不算通过。

已实际验证 Windows Rig 的原版 effect-log 回放控制，以及真实 OS kill 后
恢复 native `AgentRun` 的 pending call、宿主拒绝/批准及完成后的不重放。
这里的审批决定由宿主代码实现，不冒充 Rig 的事务审批账本；原版回放控制重建
bus/state，不能一概说每项都是 OS kill。

Taskloom 原版 `agent_durable` 实测包含精确审批、真实进程工具/模型崩溃、
未知副作用/预算、显式核对、取消和拒绝重放。Windows ADK-Rust 实测通过原生
SQLite 的 killed-charge 恢复、单次调度触发、跨进程 kill-switch 三项；只对
测试副本的平台 cfg 和线程栈做适配，底层 ADK 库未改。需要 POSIX
SIGSTOP/SIGCONT 的 stalled-worker 项明确 ignored，不能算 Windows 通过。

Linux 原版 ADK 四项 gate 已全部实际通过，包含 Windows 无法执行的
SIGSTOP/SIGCONT stalled-worker owner fencing。Swiftide 的 native
`ApprovalRequired` / `DefaultContext` 也通过真实 OS kill 后恢复控制：
错误参数的反馈返回原生 `UnfulfilledToolCalls`，原 pending 参数保持且工具
执行为零；正确批准后执行一次，恢复完成历史不重复执行。这里的检查点文件由
宿主保存，没有据此声称有跨副本事务 action ledger。

对应的固定上游实现与测试可直接查看：

- [Rig durable execution tests](https://github.com/0xPlaygrounds/rig/blob/8b9337da6e05b42fd7db022f0d5711094d80bc5e/crates/rig-cassette/tests/durable_execution.rs)。
- [Swiftide ApprovalRequired](https://github.com/bosun-ai/swiftide/blob/f556e2ac1e706b1c5dec41b304abce99556183d4/swiftide-agents/src/tools/control.rs)。
- [ADK 原版多进程 gates](https://github.com/zavora-ai/adk-rust/blob/908dbafecc833ca0877dd652922328ee0800c467/adk-durability-gates/tests/gates.rs)。

公开的 sanitized 回执在
[`acceptance/rust-framework-comparison-20261129.json`](acceptance/rust-framework-comparison-20261129.json)，
保留每题分母/结果、实际请求与用量、平台、原始记录 hash、源码/adapter/
二进制/锁文件身份、各治理控制的范围和原失败说明。原始 wire、构建日志、
源码快照/逐文件 manifest 在本机忽略的评测产物中保存，没有把实际账号凭证
写进公开回执。

首次 Rig 协议控制因系统指令的 text-block 编码被严格比较器拒绝；修复比较器后
重跑，旧失败保留。ADK 最初默认 SSE 与 Windows 栈溢出失败也保留。不能把这些
适配过程中的失败重写为成功，也不能把它们解释成总体产品质量排名。

控制器回归：`python tests/rust_framework_comparison.py`。其中的测试验证评测
设施的拒绝、上限和未知状态，以及 ignored 私有 JSON、归档内部链接物化和
越界/循环/Windows 路径别名拒绝，共 **17 项通过**；不是同行框架的验收结果。

本轮遇到满盘和 WSL 启动故障，相关失败保留。默认 WSL 工具链恢复并重新
验证为 Rust/Cargo 1.95；评测独立使用 1.99。后续编译的 cache/target 保存在
D 盘所有的 ext4 镜像，每个 shell 内完成 mount→执行→sync→导出→umount，
不假设跨 WSL 调用共享挂载。没有更改全局 WSL 内存/swap 配置。
