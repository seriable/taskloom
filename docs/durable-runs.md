**中文 | [English](durable-runs.en.md)**

<a id="checkpoints-approval-and-recovery"></a>

# 检查点、审批与恢复

启用 `runtime` feature 后，`DurableAgent` 可以为 `AgentLoop` 增加持久化执行，同时不改变单任务 API。`FileRunStore` 是本地文件系统后端；`RunStore` 和 `RunLease` 是接入其他存储的扩展接口。

```rust,no_run
use taskloom::runtime::{AgentLoop, DurableAgent, FileRunStore, Message};
# async fn example(agent: &AgentLoop<'_>) -> Result<(), taskloom::runtime::RuntimeError> {
let store = FileRunStore::new("run-state");
let durable = DurableAgent::new(agent, &store);
let state = durable.start("research-1", vec![Message::user("Research this topic")]).await?;
// In another invocation, reconstruct the same agent configuration:
let state = durable.resume("research-1").await?;
println!("{:?}", state.status);
# Ok(()) }
```

`create` 只保存一个可执行作业；`start` 会保存并执行作业。`resume` 继续已暂停或原控制器已退出的工作；如果状态已经结束、正在等待审批或正在等待核对，它会直接返回该状态，不再派发工作。当前生命周期以 `RunStatus` 为准；`RunReport` 则保存最近一次停止原因、累计用量与计数，以及对话和事件。

<a id="checkpoint-contract"></a>

## 检查点契约

`RunState` 包含格式版本、单调递增的 revision、冻结配置、执行游标、模型与工具计数、预算快照、完整对话、事件、工具尝试、审批和操作员恢复记录。恢复时，工具定义、Schema、权限、模型设置和上限必须一致。工具实现契约发生变化时，应更新工具对外声明的定义版本；如果元数据完全相同，库无法发现背后的代码已经改变。

定义更新后，旧运行的 `resume`、审批批准和 `RetrySafe` 会被拒绝，因为这些操作可能在冻结契约下继续派发。只终止或记录状态的操作仍然可用：`cancel`、拒绝审批，以及 `RecordResult` 和 `Abort` 核对。升级后，可以用它们结束已暂停、待审批或待恢复的运行，以及关联的会话轮次。格式2还绑定精确的初始消息边界，并持久化上下文投影。开发阶段格式1的作业需要使用较早的 checkout，不会被静默迁移或重置。详见[会话与上下文（英文）](sessions-and-context.md)。供应商凭据、端点、模型配置和价格由宿主应用管理。重新构造运行时，必须保持这些预期契约及币种单位一致；`RunConfig` 不会认证它们。

文件后端使用运行 ID 的哈希、每个运行独立的 OS 锁、已刷盘的临时文件、原子替换和单调 revision 检查。如果保存的检查点比存储中的 revision 更旧，操作会返回 `Conflict`，不会谎报成功。一次控制器调用期间始终持有该锁，即使异步 future 已被丢弃，只要后台文件写入仍在进行，也不会提前放弃所有权。其他 worker 会收到 `Conflict`，不能并发执行同一个运行。持久锁文件绝不会被删除。`inspect` 不获取执行锁，而是原子读取最近一次已提交检查点，因此 worker 正在执行时也能查看状态。最后一个 lease owner 会显式解锁文件，即使另一个进程曾短暂继承重复的文件描述符，也会如此；尚未完成的后台写入会一直保有所有权，直到写入结束。

检查点会在调用模型前、派发工具前，以及每次收到结果后保存。持久化失败后，不会再派发后续操作。只存在于内存中的结果不算持久完成。格式错误、内部不一致或未来版本的检查点都会被拒绝，不会被重置。默认文件大小上限为64 MiB，可在 `FileRunStore` 中配置。派发前，运行会为声明的最大答复大小、重复保存的工具状态、上下文和终止元数据预留空间；如果容纳不了这部分空间，会以 `StorageLimit` 停止。预留始终包含操作员终止记录所需的空间，约21 KiB：actor 与 note 会存储两次，并计算转义后的大小。因此，已经准入的运行仍可在上限内取消、终止或核对。原生模型答复受 `RunLimits::max_model_result_bytes` 限制，默认64 KiB；工具输出使用 `max_tool_result_bytes`。超过声明字节上限的答复不会被保留：保存的运行会进入终止状态，已观察到的费用仍保留，`resume` 不能重放该调用。父对象的提交预留及小容量存储配置，见[会话存储准入（英文）](sessions-and-context.md#session-size-limit)。

这些机制提供本地文件系统上的进程崩溃恢复，不是分布式 lease，也不是与外部服务共同参与的原子事务。断电持久性取决于文件系统与操作系统保证；Unix 上会在替换后刷盘目录元数据。存储目录包含敏感的对话与工具数据，宿主应用必须信任该目录，并对其实施访问控制。

<a id="graceful-pause-and-cancellation"></a>

## 平滑暂停与取消

`DurableAgent::with_pause(&CancelToken)` 请求在当前操作及检查点完成后、下一次派发前暂停。已经执行中的模型或工具可以完成。恢复时应使用新的控制器和暂停 token。

Agent 显式传入或环境中生效的取消 token，仍然会中断正在进行的工作。取消和额度耗尽都是终止状态，`resume` 不会静默重新激活它们。执行中的工具会保留不确定标记，供后续审计；之后记录已知结果也不会重新激活已取消的运行。对于没有其他 owner 持有的运行，`DurableAgent::cancel` 会记录操作员的 actor 和 note。如果希望对活跃 worker 的取消同样记录操作者，应通过 `with_cancel_reason` 给它提供 `CancelReason`，先调用 `record(actor, note)`，再触发取消 token。终止检查点的详情会显示 `cancelled by <actor>: <note>`。应用服务器对运行、会话轮次和工作流子运行都采用这种方式。

步骤数、工具次数与模型费用会跨多次控制器调用累计。时间上限计算累计的活跃执行时间，并向上取整到毫秒；已知的暂停或等待审批时间不计入。如果进程在某次操作中死亡，恢复时会保守地计入从已持久化墙上时钟起始时间到现在的整个间隔，包括无法确定的停机时间。恢复时发现墙上时钟倒退会拒绝继续。

<a id="approval-of-exact-input"></a>

## 精确输入审批

持久化运行默认要求审批幂等和非幂等效果。`ApprovalPolicy` 还可以要求审批读取操作或指定名称的工具，也可以由宿主在创建运行时显式预先授权另一种策略。无论审批策略如何，工具仍须通过普通的名称白名单、作用域和 Schema 检查。

`state.pending_approval()` 返回待审批请求，其中包含运行 ID、完整工具调用、冻结定义、尝试序号，以及根据这些值计算的 SHA-256 ticket。`decide(run_id, ticket, ApprovalDecision)` 会保存批准或拒绝决定，以及 actor、note 和时间；它不会执行工具。获批作业会进入暂停状态，必须显式 `resume` 才能继续。拒绝决定会终止运行。另一次尝试需要新的 ticket，先前审批会保留在审计历史中。

应用必须先认证操作者，再接受审批决定。ticket 哈希只把决定绑定到精确输入，不是身份认证签名，也不能抵御能够重写整个可信存储的人。

<a id="interrupted-tools-and-model-attempts"></a>

## 中断的工具与模型尝试

worker 停止时仍在执行的工具会变成 `Uncertain`，运行以 `NeedsRecovery` 停止。任何工具都不会自动重试，包括只读工具。带效果的工具如果失败、超时或返回不可用结果，也必须核对。使用匹配调用 ID 的 `reconcile`，并提供操作员记录：

- `RecordResult`：检查外部系统后，提供已知结果。它会完成确切的原调用，不再执行工具。
- `RetrySafe`：只允许用于只读或幂等工具。重试复用原运行 ID 和调用 ID，供工具侧去重。如果策略要求审批，就必须重新审批，并消耗另一次工具尝试。如果重试尚未派发，运行就已结束，例如新审批被拒绝、触及上限或运行被取消，该调用会保持 pending，但会话轮次仍可以关闭：先前尝试已经完成核对，宿主结果会记录其外部结果仍然未知。
- `Abort`：终止运行，不继续执行不确定操作。该调用会以显式错误结果完成，其中记录 actor、note 及外部结果未知这一事实，使运行能够关闭，也不能重复执行该次 abort。

非幂等操作不能使用 `RetrySafe`。库无法判断邮件是否已经发送、远程写入是否已经提交，或派生工作是否仍在运行。记录结果前必须检查外部效果；丢弃 future 无法回滚它。工具实现必须遵守自身声明的效果和幂等性契约。

原控制器退出时尚未完成的模型调用，可以作为新的、有界模型步骤重新尝试。其费用预留会在**派发之前**写入绑定运行 ID 的独立版本化 journal。恢复时会选用 journal 与检查点中较新的 generation，并对未观察到结果的执行中预留保守计费。崩溃不能清零先前费用或步骤计数。未报告的用量继续保持未知；账本不会为中断的尝试虚构 token 数。

自定义 `Model` 的每一次付费尝试都必须等待 `budget.reserve_before_dispatch` 完成。启用持久 journal 时会拒绝同步 `reserve`。内置 `GatewayTransport` 会让重试与 fallback 模型遵守同样的契约。journal 写入失败会阻止供应商请求。

<a id="reproducible-offline-example"></a>

## 可复现的离线示例

```text
cargo run --locked --features runtime --example agent_resume
```

默认演示会创建临时工作区，等待对精确写入的审批，重新构造控制器，并只创建一次笔记。模型是确定性的离线模型。如果希望通过多个独立进程调用，应选择新的工作区：

```text
cargo run --locked --features runtime --example agent_resume -- start ./demo-state
cargo run --locked --features runtime --example agent_resume -- show ./demo-state
cargo run --locked --features runtime --example agent_resume -- approve ./demo-state
cargo run --locked --features runtime --example agent_resume -- resume ./demo-state
```

执行 `approve` 前，应审阅输出的请求。`save_note` 工具使用 `create_new`，绝不覆盖已经存在的笔记。示例有意不自动核对被中断的非幂等写入。

`tests/agent_durable.rs` 还会在外部写入或预算预留之后，终止真实子进程，然后验证恢复、费用保留、新审批、不重复效果、写入失败、互斥及原子状态读取。这些测试不使用供应商凭据。
