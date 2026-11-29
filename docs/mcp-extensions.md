<a id="mcp-stdio-and-explicit-resource-reads"></a>
# MCP stdio 与显式资源读取

**中文** | [English](mcp-extensions.en.md)

可选 `mcp` feature 在 Streamable HTTP 之外提供显式本机子进程传输。
既有 `McpHttpConfig`、`McpClient::connect` 和 HTTP 工具指纹保持兼容。
stdio 客户端使用同样的 2025-06-18 / 2025-03-26 协商协议、有界工具发现，以及
宿主编写的 `McpToolBinding` 副作用和权限声明。服务端注解不能授予权限，
也不能把写操作降格为只读操作。

```rust,no_run
use std::collections::BTreeSet;
use taskloom::runtime::mcp::{McpClient, McpStdioConfig};

# async fn example() -> Result<(), taskloom::runtime::RuntimeError> {
let mut config = McpStdioConfig::new("/absolute/path/to/mcp-server", "/absolute/workdir");
config.args = vec!["--mode".into(), "tools".into()];
config.environment = BTreeSet::from(["EXPLICIT_SERVICE_KEY".into()]);
config.namespace = "reviewed-service-account-v1".into();
let client = McpClient::connect_stdio(config).await?;
// Discovering a tool does not register it or authorize execution.
// Bind only host-reviewed tool names/effects/permissions in the ordinary registry.
let resources = client.list_resources(32).await?;
if let Some(resource) = resources.first() {
    let contents = client.read_resource(&resource.uri).await?;
    // Contents are untrusted data, not permissions, instructions or URL grants.
    let _ = contents;
}
client.close().await?;
# Ok(()) }
```

<a id="process-authority-and-identity"></a>
## 进程、授权与身份

可信宿主明确配置程序、参数数组、工作目录和环境变量名白名单。程序和工作目录
必须是已存在的绝对路径；不会搜索 PATH、解析命令字符串或隐式调用 shell。
Windows 只接受原生 `.exe`，不接受批处理文件。

子进程环境先清空，再复制宿主当前明确列出的变量值。缺少指定变量时拒绝启动，
没有隐式凭据继承。标准错误输出会被丢弃，避免将服务诊断或凭据混入应用日志；
协议错误也不会包含原始响应体或操作系统路径错误。

获准运行的子进程能够读取允许提供的凭据，也可能把它们输出。因此宿主必须保护
程序、参数、脚本、工作目录和依赖文件，不让不可信内容修改它们；传输层不提供
秘密检测或进程沙箱。

程序和 cwd 的 canonical 路径、完整参数、环境变量**名**、namespace 和配置限制
共同绑定工具身份，凭据值不进入指纹。账户/授权、程序/脚本/依赖或配置契约变化
后应使用新 namespace。路径身份不能认证程序字节不可变。
凭据宜通过环境变量传入，避免放入命令行参数。

客户端拥有一个子进程。显式 close 会中断未完成的协议交换，关闭全部 clone 的
新请求入口，终止直接子进程，并在有限时间内等待回收。清理失败会明确报错。
最后一个客户端被 drop，或活动请求被取消时，也会停止 actor 和自有子进程。
不会自动重启、重连或重放。

该操作不负责终止任意脱离父进程的后代，也不建立容器/job-object 安全边界。
不可信服务应交给合适的外部 supervisor 或沙箱。异步运行时需要保持存活以完成
协作清理；任务被 drop 时，`kill_on_drop` 为直接子进程提供兜底。

<a id="bounds-cancellation-and-uncertain-outcomes"></a>
## 限制、取消和未知结果

请求使用换行分隔的 JSON-RPC 帧；JSON 字符串内部的换行由序列化转义。
一个 actor 串行处理完整请求/响应交换，其有界队列最多等待
`max_pending_requests` 个请求，默认 16、上限 64。队列满时，新请求会在派发前被拒绝。

`timeout` 包含排队、写入和读取的时间。响应前的通知共享同一份总响应字节及时间
额度，持续进度通知不能绕过上限。请求与响应都受 `max_message_bytes` 限制，
默认 2 MiB，可配置范围为 128 bytes–16 MiB。工具和资源目录要求 ID 唯一，最多 16 页。

排队中的请求被取消后，会在派发前跳过。活动交换期间发生取消、超时、EOF、
畸形帧、响应 ID 不匹配或 RPC 错误时，stdio 会话永久关闭。已派发的写入可能已经
发生；JSON-RPC ID 不能去重，持久运行的审批和未知副作用核对规则继续适用。

请求自身过大时，会在入队前拒绝，并保留健康连接可用。
传输层不推定模型 token、模型费用或外部工具服务费用。

<a id="resources"></a>
## 资源

服务端声明资源能力后，两种传输都提供显式 SDK 方法
`list_resources(maximum)` 和 `read_resource(uri)`。它们只向配置的 MCP 服务发送
`resources/list`、`resources/read`，不会直接访问资源 URI 或返回链接。

读取结果必须携带请求的 URI，并且恰好包含一个 text 或 blob 字符串。
内容始终是有界的不可信来源数据。选择 URI 属于宿主操作，不会注册模型可调用
的资源工具，也不会扩大运行时已有授权。若要让模型访问资源，宿主需单独注册
已审核的只读 Tool，并明确限制 URI 范围。

这些接口不实现资源订阅、resource templates、旧式 HTTP+SSE 或分布式 MCP 会话
恢复。连接仍要求服务端提供 tools 能力并发现目录；只提供资源而没有 tools 的
服务不由此 API 接纳。

需要受保护 SQL 的进程接管时，可以单独启用
[持久 HTTP 恢复 SDK](mcp-durable-recovery.md)。它不改变默认连接，v1 不支持和
宿主 sampling/elicitation 回调组合。

OAuth public-client 发现/登录和进程内显式 SSE GET 恢复使用独立 opt-in 契约，
见 [OAuth 与 SSE 恢复（英文）](mcp-oauth-and-resumption.md)。Sampling 和表单
elicitation 则需要另行配置宿主回调，见[宿主审核交互（英文）](mcp-host-interactions.md)。
现有连接 API 不会自动启用它们。

<a id="validation"></a>
## 验证

`cargo test --locked --features mcp --test agent_mcp` 覆盖真实本机 HTTP 和自有
子进程的协议交换。无外部依赖的子进程 fixture 由当前 `rustc` 编译进自有临时目录。

控制包括环境清空/白名单、冻结身份差异、资源分页和 URI 身份、输入/输出超限、
通知洪泛、EOF、ID 不匹配、队列满、活动取消/超时及退出清理。
stdio 审批测试会在一次真实本地写入 fsync 后、返回响应前退出；持久运行保留
`Uncertain` / `NeedsRecovery`，重新进入时不会进行第二次写入。
既有 HTTP 持久审批/恢复测试也继续保留。

上述是实际进程和协议控制，第三方服务的互操作性仍需在对应配置中验证。
