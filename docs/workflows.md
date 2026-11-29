**中文 | [English](workflows.en.md)**

<a id="durable-workflows-and-peer-collaboration"></a>

# 持久化工作流与 PEER 协作

需要 `v0.2.0-alpha.1` 预览版中的 `runtime` feature，以及 Rust 1.86 或更新版本。可运行完整离线示例：

```sh
cargo run --locked --features runtime --example agent_peer
```

示例运行四个原生持久化模型角色，规划两个任务，等待对两次真实文件写入的显式审批，恢复执行，拒绝第一版草稿，再批准改写稿。它会断言：文件效果共两次、planner 调用一次、writer 调用两次、reviewer 调用两次，已完成工作流再次进入时不再派发。模型是确定性的本地模型；这验证的是编排控制，不是模型质量。

<a id="dags-and-exact-handoffs"></a>

## DAG 与精确交接

`runtime::workflow` 提供 `WorkflowDefinition`、`WorkflowNode`、`WorkflowTasks`、`WorkflowRunner` 和 `FileWorkflowStore`。每个节点引用一个已注册的 `WorkflowTask`。依赖关系确定顺序；彼此独立、已经就绪的节点可以并发执行，但不超过 `max_parallel`。`Condition` 支持对已声明依赖进行存在性、相等、逻辑与和逻辑非判断。缺少处理器、存在环、条件或选择器使用未声明的输入，以及重复标识符，都会在派发前失败。

```rust,no_run
use taskloom::runtime::workflow::*;
use serde_json::json;

let graph = WorkflowDefinition::new([
    WorkflowNode::new("left", "research"),
    WorkflowNode::new("right", "research"),
    WorkflowNode::new("report", "writer")
        .after(["left", "right"])
        .select("evidence", "left", "/findings")
        .select("counterpoints", "right", "/findings"),
    WorkflowNode::new("publish", "publisher")
        .after(["report"])
        .when(Condition::Equals {
            node: "report".into(), pointer: "/approved".into(), value: json!(true),
        }),
]);
```

`NodeContext` 包含工作流 ID、节点 ID、稳定的子运行 ID、原始工作流输入、节点参数和依赖输出。选择器使用 JSON Pointer。未配置选择器时，会按名称传入全部已声明依赖；配置选择器后，只传入选中的别名。依赖被跳过时，其后继也会跳过，除非显式设置 `allow_skipped()`。实际存在的 JSON `null` 是有效输出，存储后仍会保留。精确交接内容会写入检查点，并在加载时校验，不会从不完整的模型文本中重新拼装。

`AgentWorkflowTask` 使用稳定的子 ID，委托给 `DurableAgent::start_or_resume` 执行。输出可以是文本，也可以是经过本地 Schema 校验的 JSON。审批策略、角色 system prompt、模型与运行配置，以及输出 Schema 都会冻结。注册内容、配置或上限发生变化后，恢复会被拒绝。自定义处理器必须显式维护实现契约的版本；配置指纹无法发现 Rust 代码已经改变。

<a id="recovery-and-effects"></a>

## 恢复与外部效果

工作流会在开始轮询处理器之前，保存执行意图和费用分配。已经完成的节点绝不再次调用。每个处理器必须声明一种恢复契约：

| 恢复类型 | 实现者义务 | 进程中断后的处理 |
| --- | --- | --- |
| `Pure` | 没有副作用、付费 I/O 或用量；费用上限为0 | 可以安全地重新计算 |
| `DurableChild` | 以确切且稳定的子 ID 和输入重新进入；由子运行管理效果与费用 journal | 重新进入子运行，观察其已有状态 |
| `Manual` | 其他任何带效果的实现 | 标记为不确定，由操作员记录观察到的输出或终止 |

这些是宿主实现契约，不是沙箱。效果必须发生在返回的 future 内部。取消和丢弃 future 不会撤销外部操作。工具仍保留原来的只读、幂等或非幂等元数据，以及精确输入审批规则。

使用 `WorkflowStore::inspect` 可以原子地只读查看状态，不会取得 worker 所有权，也不会派发工作。文件 lease 可在不同进程间排除并发工作流控制器。检查点写入失败会停止执行。如果子运行已经完成，但父工作流保存结果检查点失败，重新进入时会观察到子运行已完成，不会重复其工具。真实进程死亡测试还会在外部写入后终止进程，并要求对子运行进行核对。

如果原生 Agent 节点正在等待审批，应先查看 `node.child.run_id`，读取子运行的 `RunState::pending_approval()`，然后使用原角色的 `DurableAgent::decide`，传入该 ticket 以及 actor 和 note。作出决定后，再恢复工作流；仅批准不会派发工具。不确定工具需要在子运行上调用 `DurableAgent::reconcile`。之后重新进入父工作流，会继续使用已有子运行。如果子运行繁忙，工作流会保持等待，其状态记为未观察到；不会虚构成功结果，也不会释放其预算分配。

需要人工处理的不确定节点，使用 `WorkflowRunner::reconcile`，选择 `RecordOutput`，记录已观察到的结果、费用和用量，或选择 `Abort`。`RetryPure` 仅适用于非终止工作流中的纯节点。核对会记录 actor、note 和时间。每个需要取得所有权的入口，包括 `resume` 和 `reconcile`，都会先恢复此前控制器在 `Running` 状态死亡的工作流：计入停机时间，并把它留下的运行中节点转为 `Pending`（pure 或 durable）或 `Uncertain`（manual）。这样，核对一个节点不会掩盖另一个节点可能已经产生的效果。如果存储状态含有运行中节点，但工作流状态不是 `Running`，会按数据损坏拒绝加载。

不能通过父工作流的人工核对 API 覆盖 durable child 的效果。如果原生 Agent 节点的子运行已经结束，却没有可用的最终答复，该节点会失败，并指出子运行 ID；已结束的子运行不能再改变，因此不会重新派发它。

<a id="limits-pause-and-cancellation"></a>

## 上限、暂停与取消

`WorkflowLimits` 限制节点数、并发度、总派发次数（包括探查子运行恢复状态的调用）、活跃运行时间、关闭宽限时间、输出字节数，以及可选的模型费用。多次控制器调用之间等待操作员的时间，不消耗活跃运行时长。原控制器退出后仍处于运行中的调用，会保守计入直到恢复时的墙上时钟间隔；时钟倒退时会拒绝继续。被动查看状态不消耗派发次数。重复显式 `resume` 则会消耗，即使审批仍未完成，所以轮询状态应使用 `inspect`。

全局费用上限要求为每项任务声明费用上限。调度器为每个获准执行的节点预留其完整上限，必要时等待并发任务结算，并在完成时释放未使用额度。原生 Agent 的费用跨子运行恢复累计，只计算一次。未知费用仍按上限计入，并标记为不确定。自定义实现必须遵守声明的付费尝试上限；如果任意外部客户端忽略该契约，runner 无法抢占它。这项上限只覆盖模型费用，不包含独立的外部服务或工具费用。

`with_pause` 请求平滑暂停：完成已经准入的节点，不再准入新节点，然后保存检查点。`with_cancel` 或截止时间会触发子运行 token，并等待其退出，最长不超过 `shutdown_grace`。不配合退出的 manual 任务会变为不确定；durable 任务会保留子运行引用和分配额度，供直接检查。取消、到达截止时间、派发或预算耗尽，以及失败，都是终止状态；`resume` 不会重置这些上限。终止工作流中尚未确定的效果，仍须通过拥有该效果的控制器进行核对。终止标签不代表外部操作已经被撤销。

工作流状态格式为 `WORKFLOW_STATE_VERSION = 1`，运行检查点则继续使用独立的格式2。两者都拒绝不受支持的版本和损坏状态。文件根目录在构造时就会保存为绝对路径。持久化消息、输出、精确输入和事件可能包含私有数据，访问控制和保留策略仍由宿主应用负责。

事件日志没有直接截断上限：加载时会用全部 `NodeStarted` 事件检查每个节点的派发计数，丢弃旧事件会削弱损坏检测，因此改为约束日志增长。如果一次恢复没有记录任何内容，并以调用开始时相同的状态结束，例如工作流暂停后，在暂停信号仍有效时再次恢复，日志将保持不变，也不会向事件接收器发送任何事件。其他每次调用都会派发工作（受 `max_dispatches` 限制）、改变状态或核对不确定节点。因此日志随派发次数和节点数增长；此外，每个尚未记录其他内容就死亡的控制器，还会留下一个 `Resumed` 事件。

<a id="bounded-plannerexecutorwriterreviewer-flow"></a>

## 有界的规划、执行、写作与评审流程

注册四个角色，然后调用 `PeerSpec::install(&mut tasks)` 构造有界静态图。`PeerPlan::schema(max_tasks)` 和 `PeerReview::schema()` 为模型角色提供 JSON 输出契约。计划校验器会拒绝空计划、过大的计划、重复任务 ID，以及空指令。

1. Planner 生成数量有界的任务列表。
2. Executors 通过不同任务选择器并发执行；每个已经完成的子运行只执行一次，多余 worker 槽位会跳过。
3. Writer 接收计划和 executor 输出。
4. Reviewer 返回 `{ "approved": bool, "feedback": string }`。
5. 如果草稿被拒绝，就把上一版草稿与反馈用于改写，但不超过 `max_revisions`；executor 已产生的效果会保留。评审批准后会跳过后续轮次。
6. `result` 选择第一个获批草稿。改写次数耗尽会失败，不会把未经批准的草稿算作成功。

Planner、writer 和 reviewer 必须是纯转换，或仅使用只读工具的原生持久化 Agent 角色。副作用应放在 executor 中，避免评审要求改写时，隐式重复执行发布或写入角色。工具实现仍须如实声明其效果。PEER 提供基础的有界协作；这一机制尚未实现分布式 worker、任意循环图、动态组队或报告语义质量评估。
