**简体中文** | [English](application.en.md)

<a id="local-application-cli-api-and-operator-ui"></a>

# 本地应用：CLI、API 与操作员界面

`v0.2.0-alpha.1` 预览版的 `app` 功能提供打包的可执行程序和共享的持久化运行控制器，并包含 `runtime`、两种提供方适配器及 MCP。仅使用库的用户仍保留现有的最小默认功能集。

当前开发源码还支持通过 `app,database` 显式启用 [SQL Application 持久化（英文）](sql-application.md)，包括 `database-migrate` 命令。默认仍使用文件存储。独立的[多用户服务（英文）](multi-user-service.md)将经过身份认证的角色绑定到明确的项目；普通操作员 UI/API 仍是单操作员界面。

新源码检出还提供纯配置审查，以及工作流的精确预览和启动 API。新增路径、迁移方式、延后检查和当前 P2 验收边界见[工作流设计（英文）](workflow-design.md)。

<a id="install-and-run-offline"></a>

## 安装并离线运行

使用 Rust 1.86 或更新版本。只安装 CLI 时，可以使用固定的预览版本：

```sh
cargo install --git https://github.com/seriable/taskloom.git --tag v0.2.0-alpha.1 --locked --features app
```

要运行随附的离线示例，请从包含示例输入的源码检出安装：

```sh
git clone --branch v0.2.0-alpha.1 https://github.com/seriable/taskloom.git
cd taskloom
cargo install --path . --locked --features app
taskloom init taskloom.json
taskloom import approval "Approval guide" examples/knowledge/approval.md
taskloom import recovery "Recovery guide" examples/knowledge/recovery.md
taskloom run research "approval recovery"
taskloom report research
taskloom inspect research
taskloom events research
taskloom list
```

`init` 创建完整、可编辑的 JSON 配置，并拒绝覆盖已有文件。默认模型是明确标注的确定性离线演示：搜索本地知识并返回原文摘录。它不模拟通用推理，也不声称连接了真实在线模型。`report` 会根据保存的工具结果核对来源身份和精确引文，并明确报告缺失的证据。语义边界见[知识与引用](knowledge.md)。

`v0.1.0` 不包含此应用；请使用上面的预览标签或当前源码检出。本预览不包含向 crates.io 上传。公开标签、发布及托管环境验证状态记录在[交付清单（英文）](preview-delivery-roadmap.md)中。

可选的网页搜索、网页导入、PDF 上传/导入，以及由宿主注入的混合检索，见[研究工具（英文）](research-tools.md)。这些功能需要明确配置来源、服务或提取器，默认不会授予任何相关访问能力。

所有命令都可在命令前指定 `--config FILE`。相对的 `state_dir` 路径以配置文件所在目录为基准解析。`inspect`、`events`、`list`、`report`、`knowledge`、`search` 和 `import` 不会初始化提供方，也不会连接已配置的 MCP 端点；没有提供方凭证时仍可使用。其他命令会打开已配置的宿主/模型和工具绑定。

`run` 和 `resume` 等待本地 worker 到达持久化边界后，打印其完整状态。退出码 0 表示命令成功；等待审批或恢复的边界并不表示已经得到完成的答案。请检查 `status` 和 `report.stop_reason`。已结束但失败或触及限制的运行会以非零退出码结束。ID 允许 1–64 个 ASCII 字母、数字、连字符和下划线。使用已有 ID 创建新运行会失败；恢复已完成的运行不会再次派发操作。

<a id="configure-a-provider"></a>

## 配置提供方

编辑生成的配置。使用 OpenAI 兼容 HTTP 时，设置如下：

```json
{
  "provider": {
    "type": "openai",
    "base_url": "https://api.openai.com/v1",
    "key_env": "OPENAI_API_KEY",
    "namespace": "my-provider-tenant-v1"
  },
  "model": "your-model-id",
  "prices": [
    {"prefix": "your-model-id", "input_per_million": 1.0, "output_per_million": 4.0}
  ]
}
```

上面的价格仅用于演示配置，请替换为提供方实际合约中的价格。在宿主环境中导出 `OPENAI_API_KEY`。Anthropic 使用 `type: "anthropic"`、类似 `https://api.anthropic.com` 的 base URL，以及 `key_env: "ANTHROPIC_API_KEY"`；同时设置对应的模型 ID。

`base_url` 必须使用 `https://`。只有回环地址（`localhost`、`127.0.0.0/8`、`[::1]`）允许使用明文 `http://`，例如本地模型服务；否则 API 密钥将以明文跨网络传输。

顶层配置提供默认值，因此简短配置可以省略无需修改的字段。嵌套的 `limits` 和 `context` 使用完整的生成对象，请在生成文件中修改具体值。每次运行都会冻结 `output_tokens`、模型限制、工具权限、上下文策略和审批策略。提供方配置、租户 namespace、价格和系统指令也参与其冻结身份的计算。修改这些内容后会拒绝重新进入执行，但仍可只读检查。密钥通过环境变量名读取，不会写入运行定义。租户或配置改变时应使用不同的 namespace。

设置 `limits.max_cost_micros` 并提供有效价格，可限制模型支出。网关在每次付费尝试之前预留保守的最高费用，并将重试和回退计入费用。在支出上限启用时，未知价格会在派发前被拒绝。`null` 关闭这一可选费用上限。工具、外部 MCP 和检索服务可能另行收费。步骤、工具、时间和上下文限制仍然生效。原生提供方适配器有本地 HTTP fixture 覆盖；依赖某个托管模型前，请先对实际目标模型运行小规模验收任务。

<a id="start-the-operator-console"></a>

## 启动操作员控制台

设置一个至少包含 16 个非空白字符的本地 API token。PowerShell 示例：

```powershell
$env:TASKLOOM_API_TOKEN = 'replace-with-your-local-operator-token'
taskloom serve 127.0.0.1:8080
```

打开 `http://127.0.0.1:8080/`，输入同一 token 并连接。UI 提供文档上传、运行创建/列表/状态、最终文本、来源验证、有序事件、完整保存状态、暂停/恢复/取消，以及精确输入审批。token 只保留在页面内存中，连接后会清空输入框，刷新后丢失。浏览器不持久化凭证；界面不依赖外部资源/CDN，也不授予 CORS 访问。运行内容按文本渲染，不执行来源 HTML。小屏幕采用单列布局。

CLI 只绑定回环地址。库导出 `runtime::app::router` 和 `serve`，供应用自行部署。此宿主是基础的单操作员控制台，不是多租户生产控制面：它不提供 OAuth/RBAC、租户隔离、TLS 终止、分布式调度、数据库迁移、自动保留策略或可视化工作流编辑器。需要这些能力时，应在部署边界补充。控制台也支持下文介绍的持久化角色 DAG、PEER 协作和对话会话。服务重启后不会自动恢复运行。

所有 `/api` 路由（包括只读访问）都要求 `Authorization: Bearer TOKEN`。静态 UI 外壳不含秘密信息。响应禁用缓存。请求体上限为 1 MiB；UI 上传最多接受 750 KB。CLI 文件导入支持 RAG loader 的 8 MiB 上限。文件存储面向小型本地集合，列表最多返回 1,000 条运行摘要，扫描最多 20,000 个目录条目。状态检查展示最后一个原子检查点，而非推测性的内存进度。

<a id="api-contract"></a>

## API 契约

JSON 响应包含数据，或 `{ "error": "..." }`。配置/协议输入错误返回 400，权限失败返回 403，状态缺失、冲突或已有所有者时返回 409，存储/内部失败返回 500。非法 JSON 或提取器输入可能返回 Axum 的 400/422；请求体过大返回 413。未授权请求会在检查运行状态前返回 401。

| 方法与路径 | 输入 / 行为 |
|---|---|
| `POST /api/runs` | `{ "id": "research", "prompt": "approval recovery" }`；先保存新运行，再返回 202 并调度其 worker |
| `GET /api/runs` | 返回有界的摘要及数量限制；每项包含本地 worker 的活动/错误 |
| `GET /api/runs/{id}` | `{ state, job }`，包含消息、结果、用量、预算和待处理审批 |
| `GET /api/runs/{id}/events?after=0` | 最多返回 200 条有序事件；`next` 是下一个从零开始的偏移量，同时包含检查点 revision 和 job 状态 |
| `POST /api/runs/{id}/resume` | 显式调度重新进入执行；已完成的节点/运行不会重放 |
| `POST /api/runs/{id}/pause` | 向活跃的本地 worker 发信号；完成当前操作后停止 |
| `POST /api/runs/{id}/cancel` | `{ "actor": "operator", "note": "reason" }`；向本地 worker 发信号，或取消无人持有的已保存运行，不派发操作 |
| `POST /api/runs/{id}/approvals/{ticket}` | `{ "approved": true, "actor": "operator", "note": "reviewed exact arguments" }`；仅记录决定 |
| `POST /api/runs/{id}/reconcile/{call}` | `RecoveryDecision` JSON；记录已观察到的输出、安全重试资格或中止，不隐式执行工具 |
| `GET /api/runs/{id}/report` | 根据所有保存的 `knowledge_search` 输出核对最终 `CitedReport`，保留不同的语料 revision |
| `GET /api/roles` | 返回宿主配置的角色契约；请求不能授予新工具，也不能替换角色系统提示词 |
| `POST /api/workflows` | 角色 DAG 使用 `{id,input,definition}`，PEER 使用 `{id,input,peer}`；可选完整 `WorkflowLimits`；先验证和保存，再返回 202 |
| `GET /api/workflows` / `GET /api/workflows/{id}` | 有界父级摘要 / 完整保存的图、交接、事件、子运行 ID、预算和本地 job |
| `GET /api/workflows/{id}/events?after=0` | 最多返回 200 条有序父级事件，以及下一个偏移量和 revision |
| `POST /api/workflows/{id}/resume`, `/pause`, `/cancel` | 显式控制父级；取消使用 `{actor,note}`；不会重放已完成的执行器 |
| `POST /api/workflows/{id}/nodes/{node}/approvals/{ticket}` | 由节点原有角色控制器处理 ApprovalDecision；之后需单独恢复父级 |
| `POST /api/workflows/{id}/nodes/{node}/reconcile/{call}` | 由原有角色处理 RecoveryDecision；先检查实际外部效果 |
| `POST /api/sessions` | `{id}`；保存宿主的系统前缀并返回 201 |
| `GET /api/sessions` / `GET /api/sessions/{id}` | 有界摘要 / 完整的仅追加对话、已提交 turn、活跃绑定和本地 job |
| `POST /api/sessions/{id}/turns` | `{turn_id,prompt}`；先持久化绑定和持久化子运行，再返回 202；存在其他活跃 turn 时冲突 |
| `POST /api/sessions/{id}/resume`, `/pause`, `/cancel` | 操作活跃 turn；取消使用 `{actor,note}` |
| `POST /api/sessions/{id}/approvals/{ticket}`, `/reconcile/{call}` | 仅决定活跃 turn 的处理方式；之后需单独恢复会话 |
| `POST /api/sessions/{id}/abandon` | `{actor,note}` 在不确定效果已对账后确认失败的终态 turn，随后才允许新 turn |
| `GET /api/knowledge` | revision、文档摘要和 chunk 数量 |
| `POST /api/knowledge` | `{ "document": { "id", "title", "source", "text", "metadata": {} }, "expected_revision": 0 }`；原子导入/替换 |
| `DELETE /api/knowledge/{id}?expected_revision=1` | 原子删除文档/chunk，可选 CAS |
| `POST /api/knowledge/search` | `{ "text": "query", "top_k": 5, "max_bytes": 24576 }`；返回有界且携带来源的结果 |

事件 API 使用轮询和游标偏移量，不提供 websocket 或推送事件流。任务等待人工处理时，应轮询检查状态，而不是反复调用 resume。worker 错误会保留在本地控制器中，直到被淘汰或重启（最多 1,024 条 job 记录）；保存的运行状态始终具有权威性。服务重启后，保存的 `running` 状态如果没有对应 worker，表示工作已被中断，而不是自动重启的 job。显式 resume 会应用持久化恢复规则。活跃 worker 的所有权仅属于当前宿主实例；应通过它的 API/UI 发送取消信号，而不是使用另一个 CLI 进程。

<a id="workflow-roles-and-conversation-sessions"></a>

## 工作流角色与对话会话

宿主配置中的可选 `roles` 数组定义每个角色的 `name`、`system`、`output`（`{"type":"text"}` 或 `{"type":"json","schema":...}`），以及明确的 `tools` 允许列表。所有工具都必须已获宿主许可；角色不能扩大权限。空工具列表表示不允许使用工具。角色 schema 会在服务启动前验证。角色配置示例见 [`examples/app/roles.json`](../examples/app/roles.json)；付费使用前，先将 `roles` 字段合并到提供方配置，并选择模型价格和费用上限。普通离线模型只返回摘录，无法制定通用 PEER 计划；这种情况会报告输出契约失败，而不会编造已完成的工作。

`definition` 使用序列化的[工作流 DAG](workflows.md) 类型；节点的 `task` 值指向已配置的角色名称。`peer` 使用 `PeerSpec`（planner/executor/writer/reviewer 名称、`max_tasks`、`max_revisions`）。规划、写作和审查工具必须只读；产生效果的操作应由执行器承担。控制台提供 JSON DAG 输入和有界 PEER 预设。保存的图展示依赖交接、各节点支出、父级预留/不确定预算、子运行和审查 revision。内部应用输入封装保留用户的 `input` 及可选 PEER 规范，以便精确恢复生成的纯验证任务。

`WorkflowRunner::create` 只保存 Ready 工作流，不执行任务。API worker 使用保存的限制和当前角色契约恢复此检查点；如果提供方、工具、提示词或 schema 配置改变，就拒绝重新进入执行。父级创建 ID 和 turn ID 允许 1–64 个 ASCII 字母、数字、连字符和下划线。自动生成的工作流/会话子运行 ID 更长：`GET /api/runs/{id}`、事件和报告检查最多接受 128 个字符。通用运行修改路由会拒绝这些受管理的子运行 ID。请使用父级专属的决定/控制路由，确保审批始终交给拥有其配置的控制器。UI 中先选择 **Inspect child** 或 **Inspect turn**，审查精确调用并作出决定，然后再点 **Resume**。

会话在审批、暂停、恢复和进程重启期间保留原始归档及一个活跃 turn。成功的 turn 只提交一次；失败的终态 turn 会保持活跃，直到显式确认，并且必须先对账其中不确定的工具效果。归档 turn 在控制台中仍可检查，但为只读。后续 turn 复用保存的对话及配置的上下文投影策略；来源/工具消息不会被重新解释为权限授予。

`max_active_runs` 是独立运行、工作流和会话共享的准入上限。带类型的 job key 保证相同父级 ID 仍彼此独立。每个工作流内由 `max_parallel` 限制子运行并发数。API 还限制请求的图最多 256 个节点、并行度最多 32、派发次数最多 4096、输出最多 1 MiB、经过时长最多一天、关闭宽限期最多 30 秒。这些是资源边界，不是租户隔离或全局计费账户。

可使用以下可复现、模型费用为零的 UI 验收 fixture：

```powershell
$env:TASKLOOM_API_TOKEN = 'replace-with-your-local-operator-token'
cargo run --locked --features app --example app_approval -- .fixture-state 127.0.0.1:8081
```

连接控制台，选择 PEER，创建工作流，检查 `worker-0`，批准其一次本地便条写入，然后恢复。第 0 次审查会拒绝，第 1 版草稿会被接受，而执行器始终只写入一次。再创建会话并提交一个 turn，可带着对话历史走同一审批路径。fixture 的本地写入是真实操作，且被限制在给定状态目录中；规划器/审查器是确定性的。这验证控制与交接，不验证模型质量。

2026-11-27 的本地浏览器验收完成了 PEER 审批及一次修订，以及双 turn 会话，控制台无错误。集成测试另行覆盖重启、角色变更、全局准入、取消和不确定写入对账。托管环境/模型验证见[交付路线图（英文）](preview-delivery-roadmap.md)。

<a id="approvals-cancellation-and-recovery"></a>

## 审批、取消与恢复

审查待处理 ticket 的完整工具、输入、效果和权限。审批记录精确输入、操作者和说明；之后需单独点击 **Resume**。错误/过期 ticket 以及取消后的决定都会失败。审批绝不授权以后变更过的参数。对应 CLI 命令如下：

```sh
taskloom approve RUN_ID TICKET_ID operator "reviewed exact input"
taskloom resume RUN_ID
taskloom reject RUN_ID TICKET_ID operator "not authorized"
taskloom cancel RUN_ID operator "stop unowned work"
taskloom reconcile RUN_ID CALL_ID decision.json
```

核实一个不确定的外部操作后，可使用如下 `decision.json`：

```json
{
  "type": "record_result",
  "output": {"saved": true},
  "is_error": false,
  "actor": "operator",
  "note": "confirmed the original operation in the external audit log"
}
```

不要为了让任务继续而记录虚构结果。安全重试仅限非终态运行中已声明为只读或幂等的工具。取消和进程退出无法撤销远端效果。取消已被遗弃的工具会保留不确定性；处于终态的已取消运行仍可记录实际观察到的结果，但不能继续派发工作。直接取消持久化运行时，会拒绝并审计待处理审批。取消崩溃的模型操作会保留不确定的预留支出，不会发送新请求。

`serve` 收到 Ctrl+C 后先停止监听：不再接受新连接，keep-alive 连接会在当前请求完成后关闭。然后才向本地 worker 发信号，最多等待五秒，并关闭已配置的 MCP 会话。Ctrl+C 到达时已经在处理的请求仍可能完成。已中断的效果仍须对账。直接执行的 CLI 进程被杀死时，会保留已有检查点以供显式恢复。worker panic 会释放本地调度状态；其最后的持久化状态需要显式恢复，不会被静默重试。

以下示例提供带真实本地文件效果的离线审批 UI：

```sh
cargo run --locked --features app --example app_approval -- target/approval-demo
```

它使用 `TASKLOOM_API_TOKEN`，默认绑定 `127.0.0.1:8081`，并演示通过 `Application::with_model` 使用自定义模型、registry 和 policy。创建运行，审查已知的便条创建操作，批准后再恢复。每个运行只会创建一个新便条文件。示例使用的显式状态目录会保留其证据。

<a id="mcp-and-host-extensions"></a>

## MCP 与宿主扩展

在配置的 `mcp` 中添加条目：

```json
[
  {
    "endpoint": "http://127.0.0.1:8082/mcp",
    "token_env": "MY_MCP_TOKEN",
    "namespace": "my-tools-tenant-v1",
    "bindings": [
      { "name": "lookup", "remote_name": "knowledge/search",
        "effect": "read_only", "permissions": ["mcp:knowledge"] }
    ]
  }
]
```

这些明确的宿主绑定用于填充 registry/policy。仅发现工具不会自动注册其他远端工具。指定效果元数据之前，请阅读 [MCP 契约与支持的协议](mcp.md)。未经验证的效果应标记为 `non_idempotent`。绑定可设置 `"description"`，用宿主编写的文本替换远端服务的工具描述；否则远端文本会以不可信内容的形式展示给模型，并限制为 2 KiB。离线演示只搜索本地知识；如需使用任意 MCP 工具，应选择真实提供方或自定义模型宿主。

配置 `sandbox` 后，只有在 `tools` 中列出 `python_sandbox` 的工作流角色才会注册该工具。顶层运行和会话 turn 只有显式启用 `"sandbox_top_level": true` 才能获得它（默认 `false`，且要求存在 `sandbox` 配置段）。详见 [sandbox 配置（英文）](sandbox.md)。

自定义宿主可通过 `Application::with_model` 注入 `Model`、`ToolRegistry` 和 `ToolPolicy`；模型/工具契约和配置身份需要显式版本化。RAG loader、存储/检索器、上下文压缩器和工作流任务各有单独记录的 Rust 接口。API 导入接受文本，不接受任意服务端文件系统路径或可执行插件代码。

状态目录应保持私密，其中包含提示词、原始工具/结果、审批、来源和完整报告。此检出默认忽略 `.taskloom/` 目录和根目录的 `taskloom.json`；自定义路径需要宿主自行制定访问控制、备份和保留策略。

<a id="local-verification"></a>

## 本地验证

`tests/agent_app.rs` 覆盖真实 HTTP 身份认证/响应头、创建/状态/事件、语料删除后的归档来源验证、显式审批、取消、优雅暂停、容量、worker panic 恢复、重启后持久化，以及真实 CLI 子进程。崩溃进程测试还覆盖取消被遗弃的模型/工具操作，并确认不会继续派发。浏览器验收覆盖创建/查看/报告引用验证，以及审批并恢复一次真实便条写入。离线检查不需要外部密钥，也不能证明兼容所有托管提供方或 MCP 服务。托管 CI 仍是独立的检查项。
