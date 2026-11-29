**中文 | [English](agent-runtime.en.md)**

<a id="bounded-agent-runtime"></a>

# 有明确边界的 Agent 运行时

启用 `runtime` feature，可以在 taskloom 的类型化任务执行器之上增加自主工具调用。`AgentTask`、`PromptTask`、它们的录制数据以及 transport API 均保持不变。运行时使用模型协议原生的工具消息，不使用要求模型输出 JSON 动作的提示词协议。

```text
cargo run --locked --features runtime --example agent_loop
cargo run --locked --features runtime,openai --example agent_openai
```

第一个示例是确定性的离线示例：模型作出三次决策，期间执行两次能够精确关联的工具调用。第二个示例需要设置 `OPENAI_API_KEY` 和 `TASKLOOM_MODEL`，也可设置 `OPENAI_BASE_URL`；它可能产生模型服务费用。请选择支持 Chat Completions 工具调用的模型与端点。

<a id="contracts"></a>

## 执行契约

- `Message` 表示 system、user、assistant 和 tool 角色的历史消息。`AssistantTurn` 包含文本、`ToolCall`，或两者；`ToolResult` 必须引用确切的调用 ID。工具输出始终保留在 tool 角色中。初始历史必须具有完整且唯一的调用与结果关联；新调用 ID 不得复用本次运行中已经出现过的 ID。
- `ToolRegistry` 在注册时冻结工具定义，并编译 JSON Schema 校验器。Schema 的根必须是对象，禁止获取外部引用。重复或无效的工具名称、无效的 Schema 都会被拒绝。
- `ToolPolicy` 默认拒绝所有工具。宿主必须逐个按名称允许工具，并授予工具声明的全部权限作用域。不可用工具不会展示给模型；模型虚构或未经授权的调用会在派发时被拒绝。
- 每批工具调用都会在第一个工具执行前，统一校验工具可用性、权限与参数。工具顺序执行，绝不自动重试。成功输出有字节上限，错误信息也有界限。只读工具的失败会作为错误结果返回模型。
- 带外部效果的工具如果失败或超时，运行会停止，因为外部操作可能已经成功。`ToolEffect` 描述实现者作出的保证；它本身不会强制实现幂等性，也不会创建沙箱。
- `ToolContext` 提供运行 ID 和调用 ID，供下游系统去重。工具在应用进程内执行，具有该应用的权限，因此每个工具内部都必须实施作用域检查，例如限制可访问的文件系统根目录或远程主机。工具工作必须是异步的：阻塞代码和同步事件回调不能被 Tokio 的截止时间抢占。丢弃 future 也不能撤销已经发生的写入。

<a id="loop-and-observability"></a>

## 执行循环与可观测性

使用 `Model`、工具注册表和模型 ID 构造 `AgentLoop`，配置权限策略与 `RunLimits`，然后调用 `run(run_id, messages)`。即使发生失败、超时、取消或触及上限，执行循环也会返回可序列化的 `RunReport`。只有停止原因为 `Completed` 时，`final_text()` 才返回最终文本；调用者必须检查 `stop_reason`。

步骤数和工具调用次数都在派发前检查。一个步骤指一次模型决策；网关的瞬态重试和 fallback 属于该步骤内部的调用尝试。运行截止时间覆盖整个循环，每个工具还受独立超时限制。显式传入或环境中生效的 `CancelToken` 会中断模型或工具的 future。

`RunEvent` 包含有序序号、相对时间，以及本次运行内的关联信息。同步事件接收器可以把事件转发到应用通道；报告也会保留事件与完整对话。网关的调用尝试跨度、用量、重试、并发准入和熔断器仍然生效。即使模型答复被拒绝，或其中的工具参数格式错误，已报告的用量也会保留。报告包含用户内容和工具内容，应由应用实施适当的存储访问控制，不应不加区分地全部写入日志。

原生的 OpenAI-compatible 和 Anthropic 适配器目前使用非流式工具轮次。它们都会拒绝被截断、被拒绝、为空、不受支持或内部不一致的轮次。现有的单任务文本流式输出保持不变。

<a id="run-wide-model-spending"></a>

## 整次运行的模型费用

`max_cost_micros` 的单位是网关价格表币种单位的百万分之一。设置上限后，每个尝试使用的模型，包括重试和 fallback 模型，都必须具有有限且非负的价格。派发前，网关会按**模型配置的完整上下文作为输入，加上请求的输出**预留费用，并向上取整。这种策略有意采用保守边界，因此小任务所需的预留额度也可能高于最终实际费用。

供应商报告完整用量后，会按配置价格结算预留。用量未知、仅部分报告、传输失败或取消时，都会保守地按预留上限计入费用。`BudgetSnapshot` 区分已计入、执行中和不确定的费用。如果剩余额度容纳不了下一次预留，就不会再发送该次尝试。用量账本与预算预留不同：账本只记录供应商已报告的 token 和费用，而预算计入额还包括结果不确定的调用尝试。

这些限制依赖正确的模型参数配置、价格以及供应商计费行为。它们不限制外部工具费用，也不保证供应商账单不会超出某个金额。实现公共 `Model` trait 时，所有付费尝试都必须遵守同样的预留契约。持久化运行应使用异步 `reserve_before_dispatch` 方法。内置 `GatewayTransport` 实现会自动处理这项契约。

<a id="current-development-boundary"></a>

## 当前开发边界

`DurableAgent` 已提供带版本的检查点、精确输入审批、平滑暂停与恢复，以及对不确定效果的显式核对。使用方法见[恢复指南](durable-runs.md)和离线 `agent_resume` 示例。仅有普通 `AgentLoop::run` 返回的报告，仍不足以完成崩溃恢复；需要这项保证时，应使用持久化控制器。单任务答案录制与回放不会记录原生 Agent 轮次或工具副作用。

`SessionManager` 将连续的会话轮次绑定到持久化运行。可选的上下文投影会在限制模型输入的同时，保留完整历史归档，详见[会话与上下文（英文）](sessions-and-context.md)。工作流编排、RAG 和应用服务器/UI 仍在持续开发，进度与边界见[路线图（英文）](agent-roadmap.md)。
