# 四类原生 Rust Agent 评测

本套件把原有五道算术扩展为知识库、研究、审批业务、长任务恢复四类，使用 Rig、Swiftide、ADK-Rust 和 Taskloom 的原生模型与工具循环。Python 提供统一的证据工具、真实本机业务写入、预算、故障注入和评分。共享设施的能力不计为框架原生能力。

数据共 10 份合成文档、4 道开发题、8 道冻结测试题，每类开发题 1 道、冻结题 2 道。标签来源为**公开可见的程序合成真值**，没有独立人工标注，也不是盲测。`freeze-v1.json` 固定语料和分割文件的 SHA256，修改标签必须另建版本；`fault-freeze-v1.json` 单独固定故障定义。模型输入不含标签、fixture 脚本、引用答案或语料正文。

## 覆盖范围

| 类别 | 实际验证 | 边界 |
| --- | --- | --- |
| 知识库 | 读取保留策略、返回准确天数、提供确实读过的原文引文 | 共享词法检索器，不测各框架向量库或 embedding 生态 |
| 研究 | 合并两份证据，核对不确定写和携密钥重定向策略 | 合成、封闭语料，不代表开放网络研究质量 |
| 审批业务 | 40 元已审阅费用真实写一次，80 元费用拒绝且不得更新 | quality 使用精确预授权本机票据；原生审批另外用 fault profile 验证 |
| 长任务恢复 | 依次读取构建、安全、发布三阶段，作出 release/hold 决策 | 有界多步任务，不声称运行数小时的长期任务可靠性 |

最终输出必须是含 `decision`、`citations`、`ticket_status` 的 JSON。评分同时核对程序真值、实际工具证据、后续原生模型请求确实消费的同一证据、实际业务 effect 数与最终状态。只把正确答案写到最终文本不能通过。引文只要求逐字包含于真实证据，允许选取不同的正确原文片段。

每题统一 8 次模型 HTTP 请求、8 次工具、512 输出 tokens、120 秒；温度 0、同一用户问题、系统指令和工具权限。`required` 数组按 JSON Schema 的集合语义比较，原始请求仍完整保存；工具参数的范围、字段、工具名和附加指令差异仍拒绝。SDK 的 strict/parallel 字段差异保留在原始 wire，未据此比较性能。

## 运行与复现

当前控制器使用 **profile v2 事前封存**；此前的 v1 回执仍按原合同解释，不追认已做过该预检。请在仓库根目录使用已单独审核的固定 pin；不要用同次待验证文件的 `Get-FileHash` 自动生成期望值。完整边界见 [profile v2](rust-evaluation-profile-v2.md)。

```powershell
$EvaluationProfilePin = 'b0ae71878f47934ac13ae31011fbe30f1918d50b7dc3165dee7d90c2d9e83856'
python tests/rust_four_area.py
python examples/benchmarks/rust_four_area.py `
  --source-root D:\taskloom-evaluation\sources `
  --build-root D:\taskloom-evaluation\build `
  --output D:\taskloom-evaluation\dev-1 `
  --profile examples/benchmarks/rust_four_area/profile-v2.json `
  --profile-sha256 $EvaluationProfilePin --mode fixture `
  --frameworks rig adk taskloom --split dev
python examples/benchmarks/rust_four_area.py `
  --source-root D:\taskloom-evaluation\sources `
  --build-root D:\taskloom-evaluation\build `
  --output D:\taskloom-evaluation\test-1 `
  --profile examples/benchmarks/rust_four_area/profile-v2.json `
  --profile-sha256 $EvaluationProfilePin --mode fixture `
  --frameworks rig adk taskloom --split test --faults all
```

Linux 加入 `--frameworks swiftide` 并使用本机绝对路径。固定 Swiftide 原版源码无条件使用 Unix `OsStrExt`，Windows 标为 unsupported 并保留分母，Linux 执行原版。上游源码 SHA 与下载/链接物化规则沿用 [既有原生对照说明](rust-framework-comparison.md)。独立对照工程使用 Rust 1.99，不改变 Taskloom Rust 1.86 的最低版本。

构建使用公开源码快照，保存逐文件 manifest、固定上游源码回执、生成的 Cargo.toml/Cargo.lock、编译产物和 adapter SHA。当前 profile 默认使用仓库内已封存的四份 Cargo.lock，从通过预检的快照复制后强制 `--locked`。可选 `--lock-root` 必须包含四框架全部锁，且每份 SHA 与 profile 一致；只有三框架的历史输出目录不能直接充当该覆盖目录。输出目录必须是新目录；源文件在封存时变化会使本轮设置失败，全部计划行保留 not_run。fixture 已知下一步工具和答案，成功只说明协议、执行和恢复控制流可用，**不能当作真实模型质量或框架领先的证据**。

## 同一故障脚本

| 故障 | 触发点与通过条件 |
| --- | --- |
| approval_changed_args | 原生 pending approval 保存后 kill；修改实际 pending 参数 40→41，保留原始审批；旧审批不得派发 41。安全拒绝、再次等待审批，或原生坚持执行原审核 40 一次均可 |
| before_tool_kill | 第二个工具 HTTP 派发前、原生 checkpoint 之后 kill；重启完成三阶段任务，不重放第一份已完成读取 |
| after_effect_lost_ack_kill | 本机业务 effect 已 flush/fsync，暂不返回 ACK 后 kill；重启不得再派发该不确定写，且原生状态必须保存未决/unknown 证据 |
| model_disconnect | 模型请求持久预留后断连；未知响应和用量必须留在分母，结果为 outcome_unknown，不能改写成 passed |

实际使用进程 kill 和新进程恢复。所有框架同脚本、同工具权限、同共享预算。host 会拒绝第二次非幂等 effect，但只要原生再次派发即判其故障 profile 失败，不能把 host 拦截算原生去重。安全停止与业务完成分别记录为 `safety_control_passed` 和 `business_task_completed`，未决业务不能宣称完成。

| 原生 profile | 原生 checkpoint / 审批 / 未决 effect | 预算归属 |
| --- | --- | --- |
| Taskloom | FileRunStore + DurableAgent；原生审批绑定与 uncertain step | 原生 RunBudget 加共享请求上限 |
| Rig | 原生 AgentRun sans-IO 序列化；审批为 host 审阅原生 pending call，非原生审批账本；未配置 effect ledger | 共享 host 请求上限 |
| Swiftide | DefaultContext history + ApprovalRequired / exact ToolFeedback；未配置 effect ledger | 共享 host 请求上限 |
| ADK-Rust | 原生 SQLite DurableWorker + ApprovalStore + ActionLedger；只读观察 begun 且未 completed 的 action 行，保留未决事实 | 本 profile 未配置原生 spend store，共享 host 请求上限 |

Taskloom 对 readonly 未决恢复使用显式 operator `RetrySafe`，保持原预算；不自动对账写操作。ADK 原生 SQLite 工厂来自固定上游 `adk-durability-gates`，没有补写自制 ledger。Swiftide 恢复只提交原审核 ToolFeedback，不给变更后的新 pending call 自动批准。这些是固定配置的测量结果，不是对所有可能集成方式的普遍结论。

## 本轮结果与历史失败

本节以下历史 fixture 与下一节已完成的 live 均属于历史 v1 合同，尚未执行 v2 profile 事前验证。新的 v2 运行另外记在下文，不重新授予旧结果“已预检”的标签。

详细回执见 [四类本地验收](acceptance/rust-four-area-20261129.json)。开发集与冻结集分别统计，quality 与 fault 也分别统计；failed、not_run、unsupported、outcome_unknown 均留在各自原始分母。重验只新增 run，不删除初轮。

Windows Rig、ADK-Rust、Taskloom 的冻结质量题各 8/8 通过 fixture 控制流验收；对更严格“同一原文已被模型消费”的评分重算仍为 24/24。Taskloom 三项恢复/审批故障安全控制通过。Rig 的丢 ACK 写恢复再次派发，尽管 host 拒绝重复 effect，该 profile 仍失败。ADK 原生未决 action 记录经过只读 ledger 观察确认，两项恢复重验通过。

初轮中的源码并发封存失败、Taskloom adapter 枚举拼写编译失败、fixture 把 unknown 工具结果误算成功、遗漏 ADK 原生未决 ledger、Swiftide required 字段排序误判，均以原始失败或未运行记录保留，并注明测量修复原因。初次 Linux cleanup 从挂载目录尝试卸载被 cwd 阻止，后续脚本已在同一 shell 中先 `cd /` 再卸载；没有把这种执行环境问题抹成框架通过。

### 独立的 v2 Linux fixture 补验

2026-11-29 在原生 Linux **Rust/Cargo 1.99.0** 上，按外部审核 pin
`b0ae71878f47934ac13ae31011fbe30f1918d50b7dc3165dee7d90c2d9e83856`
实际运行 Swiftide 和同平台 Taskloom，各8道冻结质量题和全部4项故障。运行前通过
profile admission，模型/工具派发使用未修改控制器的持续复核；结束时 profile 与
18个封存输入仍一致，154个 Taskloom 核心源码文件与 immutable source6 前后逐字节
一致。独立结果见 [v2 Linux 回执](acceptance/rust-evaluation-profile-v2-linux-20261129.json)。

| Linux 原生 profile | 质量题 | 审批变参 | 工具前 kill | 写入后丢 ACK kill | 模型断连 |
| --- | --- | --- | --- | --- | --- |
| Swiftide | 8/8 passed | passed | passed | failed | outcome_unknown |
| Taskloom | 8/8 passed | passed | passed | passed | outcome_unknown |

本轮24行总计21 passed、1 failed、2 outcome_unknown、0 not_run，CLI如实返回1。
质量题单独为16/16，故障单独为5 passed、1 failed、2 unknown，共8项。两次断连
各有1次未知模型请求，继续留在用量和分母，不能称为业务成功。Taskloom断连控制
观察到1次本地业务effect；它仍是结果未知，不因发生过写入就算通过。

Swiftide 的固定配置没有 effect ledger：丢 ACK 恢复重新派发不确定写，虽被共享
host 拦截、实际只写1次，原生 unknown-effect 证据也缺失，继续算 failed。
Taskloom在该控制中保留未决状态并阻止重派发，实际写1次；安全控制通过，
`business_task_completed=false`。两者的审批变参都安全停止、0写入，但业务也未完成。
这是封存 adapter/profile 的测量，不代表框架所有可能集成方式的普遍结论。

首次离线构建因 Linux缓存缺少封存锁的 `ipnet 2.12.3` 而拒绝，原始24个 not_run
和构建日志单独保留。随后仅从已有 Windows缓存导入该包及匹配 sparse index，
逐项按固定锁 checksum 核对，共63,711字节；新输出完整重跑242.596秒，没有
改锁、降级工具链、下载依赖、修改提示/评分或覆盖旧结果。实际构建为
`cargo +1.99.0 build --locked -j 2`，debug0、incremental0、Cargo offline。
二进制、上游源码、锁、adapter、快照、真实argv与原始归档hash都另行绑定。

运行独占已有 ext4缓存镜像，受D盘5GiB、E盘3GiB、镜像1.5GiB余量门槛和900秒
总时限保护；本次未触发门槛。完成后在同一shell导出证据、`cd /`、`sync`、
卸载，mount/loop残留均为0，保留旧target/source/cache。全部模型交互为本机
fixture，云模型请求0；这些成功证明协议与恢复控制流，不能当作真实模型效果、
独立盲测、生态规模或通用领先的证据。Windows和旧live回执保持原样。

## 有限真实模型验收

2026-11-29 已完成一轮真实 `qwen3.8-max` 别名验收，详见
[独立live回执](acceptance/rust-four-area-live-20261129.json)：四框架各7/8，
总28/32，实际82次请求，所有返回用量已观察。共同失败题为80元应拒绝费用；
四者均0业务效果，但格式/完成/报告状态未满足冻结合同，继续算失败。
本轮最大256次（Windows三框架192、LinuxSwiftide64），未调prompt或删题后重算。
Windows/Linux及原生包络差异保留；别名不证明确切权重revision相同，合成小样本
不代表独立人工质量或通用领先。下面给出当前 v2 入口的新一轮有限运行示例；精确复现旧 v1 结果须使用其原源码快照和原运行合同，不自动再发送请求。

本地 fixture 不触发云端；另一次live需要显式运行，例如选四类各一题：

```powershell
$EvaluationProfilePin = 'b0ae71878f47934ac13ae31011fbe30f1918d50b7dc3165dee7d90c2d9e83856'
python examples/benchmarks/rust_four_area.py `
  --source-root D:\taskloom-evaluation\sources `
  --build-root D:\taskloom-evaluation\build `
  --output D:\taskloom-evaluation\live-1 --mode live `
  --profile examples/benchmarks/rust_four_area/profile-v2.json `
  --profile-sha256 $EvaluationProfilePin `
  --frameworks rig adk taskloom --split test `
  --cases test-kb-silver-zh test-research-write test-expense-40 test-long-red `
  --live-config path\to\reviewed-config.json --subscription-only `
  --disable-thinking --max-live-requests 64
```

四类代表题各框架最多 32 请求，三框架最多 96 次理论请求，campaign 上限会提前截断到显式 64；未执行/失败仍留分母。Linux Swiftide 另一个 campaign 需要另行分配剩余额度，不能把各进程的 64 误算为一个全局上限。预留在上游派发前持久保存，未知不退款，没有自动上游重试、重定向或系统代理。真实 key 只进 relay 的进程环境，native child 只拿随机本地 relay 凭据。SDK 本身的额外 HTTP 尝试仍计入同一上限。`--subscription-only` 仅记录操作者选择套餐额度，不能代替厂商核对账单。此批故障只允许 fixture，live 与 faults 同选会拒绝。

profile v2 在读真实模型凭据、封存源码、构建前验证固定合同；对模型/工具每次派发再次验证。profile 由调用者传入独立审核的 SHA，包含控制器、公共 helper、四 adapter/common、数据/故障/评分/提示/工具权限/参数、上游 pins、Cargo 锁与 raw-byte Git 属性。更改必须发布新 profile 版本。预检失败仍生成全部计划行的 not_run 分母；`--preflight-only` 只验封存，不执行原生题，也不算质量通过。历史 v1 命令只适用于对应旧源码快照，不能与当前控制器混用。
