# Runtime cassette：边界录制、受控重执行与新分支

`runtime::replay` 录制的是 `Model::generate` / `Tool::execute` 的输入与结果，和原来的 `Environment::Recording` typed-task 答案缓存、starter `replay ID` 历史播放是三种不同入口。

| 入口 | 行为 | 实际模型/工具 |
| --- | --- | --- |
| `replay ID` | 显示已保存消息和事件 | 不执行 |
| `CassetteRecorder` | 先持久化 Pending，再调用真实 callback，保存结果 | 真实调用；模型由原 adapter 预留/结算预算 |
| `ReplaySession` | 重新经过 durable 状态机、权限检查、精确审批和边界 cursor，返回当时的模型/工具结果 | 没有真实 model/tool 对象，没有 live fallback |
| `BranchPlan` | 用当前宿主和新 system/user 输入创建新 run | 创建本身不派发；后续显式 resume 使用当前宿主模型/工具和新审批 |

## 绑定与失败规则

版本 1 绑定宿主选择的代码 SHA-256、模型/账号配置 SHA-256、origin run ID、完整 `RunConfig`（模型、label、采样参数、输出限制、工具定义、权限、审批策略、预算、输出策略）和初始输入。每条边界有顺序 cursor；模型请求的历史、完整工具定义与参数、工具 call ID 都必须精确一致。

源指纹是宿主的责任：应绑定已审阅程序/制品及依赖，不能随意填写常量冒充代码验证。starter 自动将自身源码与实际可执行文件一起计算 SHA-256，因此替换程序或依赖重新构建后须创建新分支。SDK 不扫描任意磁盘，也不认证发布者身份。

录制文件使用独立 OS 锁、create-only 创建、flush/fsync 和原子替换；开始意图必须写入成功后才调用 inner。一个录制器只允许顺序边界，不接纳并行 callback。最多 4096 条边界、16 MiB 文件；写入失败会 poison 当前 recorder，不能继续派发。锁是本机进程排他，不是分布式数据库租约。

取消、超时、进程强杀、callback 错误、结果落盘失败都会保留 Pending/Failed 或未确认预算。成功文本不代表最终用量已知。此类 cassette 可检查摘要/比较，但不能继续录制、seal、重执行或创建分支；没有“忽略分歧”“清理 unknown”或自动补偿入口。原 RunStore 的人工核对也不会偷偷修改 cassette；需单独保存核对证据，不能把未知重标为已成功录制。

只有成功结束、全部边界匹配完整 transcript、所有工具结果已知且预算无不确定项的 run 才能 seal。sealed 文件不可追加。摘要/校验和用于一致性检查，**不提供不可信文件的发布者认证，也不证明外部副作用全局 exactly-once**；目录和文件必须是受信任的私有应用状态。

## SDK 最小流程

1. 用当前宿主创建 `AgentLoop` / `DurableAgent`，调用 `create` 保存尚未派发的新运行。
2. `CassetteContract::for_run(source_sha, provider_sha, &created)`，再 `CassetteRecorder::create(path, contract)`。使用 `recorder.model(&real_model)` 和 `recorder.tool(real_tool)` 重新注册相同定义、构建相同 Agent 配置，然后 `resume`。
3. 审批仍通过宿主的 `DurableAgent::decide`，不由 cassette 代替人决定。跨进程继续时用冻结合同 `CassetteRecorder::open`，始终使用 wrappers。绕过 wrapper 运行不会补录；最终 transcript 不匹配就无法 seal。
4. 完成后 `recorder.seal(&completed)`。真实付费调用的预留、unknown 和计费完全由 inner Model / 原预算 journal 处理；recorder 不另行收取或退款。
5. `CassetteSnapshot::load(path)?.replay(expected_source, expected_provider, NEW_ID)`，再 `start(&store)`。写类型工具仍停在新 `waiting_approval`；用 `ReplaySession::decide` 审阅新 ticket，再显式 `resume`。新的进程可重新加载 cassette 和 replay run，核对已保存 transcript 后恢复精确 cursor。

ReplaySession 内部仅构造私有 replay Model/Tool，不能注入真实 callback。replay label 绑定 cassette hash，普通 live Agent 不能接管这个运行；origin run ID 也不可重用。旧审批记录不会复制到新 run，旧 ticket 对新 run 无效；原策略要求审批的工具仍需新 ticket，不把原本显式免审批的策略改写成另一策略。重执行预算仅有零值本地 reservation，原始模型账单保留在原录制/原 run 中，不将历史费用重复算为新调用。

`snapshot.compare(&other)` 返回配置/输入/边界差异的 SHA-256 和 cursor，不直接输出 prompt、参数或结果。`snapshot.branch(NEW_ID, fresh_messages, new_source)` 只接纳新的 system/user 输入，不接纳旧 assistant/tool 结果；`plan.create(&current_host)` 只创建 Ready 运行。plan 没有旧 grants、工具、预算或审批；当前宿主决定这些合同。需要新 lineage 记录时，宿主应显式私下保存序列化 plan；starter 会 create-only 保存到 `.taskloom/branches/`，该回执与 RunStore 不是同一事务，创建失败需检查现状，不能自动执行。

## CLI 和 starter

主 CLI 的冷检查无需模型配置或密钥：

```sh
taskloom cassette-inspect sample.cassette.json
taskloom cassette-diff old.cassette.json new.cassette.json
taskloom cassette-branch-plan old.cassette.json new-run NEW_SOURCE_SHA messages.json
```

`messages.json` 是新的 `[{"role":"system","content":"..."},{"role":"user","content":"..."}]`，最多 1 MiB。branch-plan 输出包含私有输入，不是脱敏摘要，也不修改运行/权限。

用显式 `--config` 指定保存 replay run 的本地/SQL store；这些命令不初始化模型、MCP、embedding、遥测客户端，SQL store 仍需配置的数据库身份：

```sh
taskloom --config taskloom.json cassette-replay sample.cassette.json replay-1 SOURCE_SHA PROVIDER_SHA
taskloom --config taskloom.json cassette-approve sample.cassette.json replay-1 SOURCE_SHA PROVIDER_SHA NEW_TICKET operator "reviewed simulated operation"
taskloom --config taskloom.json cassette-resume sample.cassette.json replay-1 SOURCE_SHA PROVIDER_SHA
```

生成项目提供 `record ID PROMPT FILE`、`record-resume ID FILE` 和上述 cassette 操作的简化入口，完整命令见生成项目 README。真实录制必须沿用该项目的明确单价/费用上限；离线 fixture 成功只证明接入控制。

## 私有数据与支持边界

原始 cassette 可能包含 prompt、工具参数/输出、文档原文、完整原运行审批历史和 provider 私有推理/签名状态，**不是脱敏数据**。opaque state 原样持久化并只在匹配的模拟模型结果中返回，不变成权限/系统指令，不发送到其他 provider。不要上传到公共仓库或日志；starter 默认忽略 `*.cassette.json` 及其 lock，推荐保存在 `.taskloom/`。

`CassetteSummary` 和差异比较只暴露版本、hash、数量、cursor/状态；失败类别不保存原始 callback 错误字符串。没有自动网络上传、OTLP export、共享 registry 或自动公共发布。需要导出原文件时由宿主显式选择目的地和审阅原文，hash 不会消除隐私风险。

CLI 的待审批详情和 branch-plan 刻意显示操作者需审阅的新参数/输入，属于私有操作输出；不要把这些输出当成脱敏摘要。SDK 是可信宿主接口，不认证远程用户；租户/项目/owner 的导入、导出授权必须由宿主执行，并纳入宿主身份绑定。

v1 不支持 context 压缩/重写、skill 注入、并行 Model/Tool、跨模型 fallback、输出修复重写，也不重执行任意进程/文件/网络的内部指令。合同/边界不匹配会拒绝，不静默降级。已验收的是本地文件 cassette 与本地 FileRunStore、真实独立进程/OS 强杀；不由此认证多机共享文件系统、SQL owner 在任意 I/O 停顿下的可用性或外部云效果。

验收：`cargo test --locked --features runtime --test runtime_cassette`，以及 `examples/starters/accept.py` 的三个实际生成项目。内部 ignored worker 仅由拥有它的测试进程创建和终止，不是跳过待验收功能。

2026-11-29 的三模板冻结版本、源码/锁文件/制品身份与实际进程验收见 [验收回执](acceptance/runtime-cassette-20261129.json)。它不预先认证之后添加的模板或变更后的源码。

之后新增business的最终v5四模板已另行在Windows/Linux分进程验收，旧回执不覆盖。
当前四模板的源码、复制审批状态的新目录拒绝和边界回放结果见
[四项交付](four-area-delivery.md)与[总回执](acceptance/four-area-local-20261129.json)。
