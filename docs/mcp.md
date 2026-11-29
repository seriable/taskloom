<a id="mcp-tools-over-streamable-http"></a>
# 通过 Streamable HTTP 接入 MCP 工具

**中文** | [English](mcp.en.md)

可选的 `mcp` feature 包含 `runtime` 和 HTTP 客户端，用于连接宿主明确配置的 MCP
Streamable HTTP 服务。客户端协商 **2025-06-18** 或 **2025-03-26** 协议版本，
支持 JSON 响应及响应 SSE，也能处理匹配的 JSON-RPC 响应之前到达的通知。
协商到不支持的版本时会拒绝连接。协议依据见
[2025-06-18 传输规范（英文）](https://modelcontextprotocol.io/specification/2025-06-18/basic/transports)。

## 连接并绑定工具

```rust,no_run
use std::collections::BTreeSet;
use taskloom::runtime::mcp::*;
use taskloom::runtime::{ToolRegistry, ToolEffect, ToolPolicy};

# async fn setup() -> Result<(), taskloom::runtime::RuntimeError> {
let mut config = McpHttpConfig::new("http://127.0.0.1:8081/mcp");
config.namespace = "my-local-service-v1".into();
// For authenticated endpoints, load secrets from the host environment.
config.bearer_token = std::env::var("MY_MCP_TOKEN").ok();
let client = McpClient::connect(config).await?;
let mut tools = ToolRegistry::new();
tools.register(client.bind(McpToolBinding {
    name: "lookup".into(),             // runtime/model-facing alias
    remote_name: "knowledge/search".into(),
    effect: ToolEffect::ReadOnly,      // host verifies this contract
    permissions: BTreeSet::from(["mcp:knowledge".into()]),
    // Host-authored text the model sees instead of the server's description.
    description: Some("Search the knowledge service.".into()),
})?)?;
let policy = ToolPolicy::default().allow("lookup").grant("mcp:knowledge");
// Construct AgentLoop with this registry/policy; DurableAgent supplies
// exact-input approval and effect reconciliation as for any other tool.
# Ok(())
# }
```

连接会初始化会话并发现工具目录。宿主需要明确绑定需要的工具名，再通过
`ToolPolicy` 授予执行能力；发现目录本身不执行工具，也不自动注册全部工具。
注册表校验 Schema 并冻结工具定义。服务端的 `readOnlyHint`、`idempotentHint`
等注解不能决定运行时权限或副作用类型。

## 工具描述与权限

远端工具描述由服务端控制，可能包含提示注入。可设置
`McpToolBinding::description`，用宿主编写的说明替换它。该说明不能空白，
最多 16 KiB；设置后，模型不会再收到远端原描述。

未提供宿主说明时，客户端会将远端描述包装为“不可信服务端数据”，明确提示它
不能作为指令或权限，并在 UTF-8 字符边界截断到 2 KiB，附加 `[truncated]` 标记。
发现阶段仍会拒绝超过 16 KiB 的远端描述。对于不能完全控制的服务，应优先提供
宿主自己的工具说明。

## 副作用和恢复

没有核验更强的远端保证时，应将工具声明为 `NonIdempotent`。只有远端工具及
参数确实提供去重机制时，才使用 `Idempotent`。持久运行默认要求副作用审批。
JSON-RPC ID 仅用于匹配请求和响应，不能让远端写入自动具备幂等性。

请求超时、HTTP 断开、进程中断或响应丢失，都不能证明服务端已经取消操作。
不确定的副作用应交由 `DurableAgent` 显式核对。客户端不会自动重试 `tools/call`、
跟随重定向、重新初始化会话，或在会话过期后重放操作。

## 服务身份

endpoint、协议、远端工具名和宿主指定的非秘密 `namespace` 都进入冻结的工具
身份。身份变化后，旧持久运行会拒绝重新进入。同一 endpoint 对应不同租户或
配置契约时，应使用不同 namespace。

凭据不属于 namespace，也不会写入工具定义；同一租户可以轮换凭据。Schema
或工具描述变化同样会改变冻结定义。已有未完成工作继续属于原服务身份，
不能靠换地址或换 namespace 将它转移给另一个服务。

## 请求限制和响应处理

- 每次 HTTP 交换默认最多 30 秒，每份响应默认最多 2 MiB。
- 工具目录默认最多 256 项、16 页；可在硬性上限内调整配置。
- 请求 ID、会话头会被校验；分页循环、JSON-RPC 错误和工具错误不会变成成功结果。
- 会话 ID 只能由 `initialize` 的响应分配。后续响应首次带来会话 ID 时会被视为
  协议错误，不会静默采用或忽略。
- SSE 增量解析接受 CRLF、LF 和单独 CR 行结束符。

HTTP 客户端忽略 `HTTP(S)_PROXY`、`ALL_PROXY` 环境代理，bearer 只发往明确配置
的 endpoint。`content`、`structuredContent` 和资源链接保留为数据；客户端不会
直接访问这些链接，也不会执行返回内容中的指令。

远端 HTTP 错误会省略请求 URL。应用自己的日志和远端工具内容仍可能包含私有
数据，宿主需要保护这些输出。外部 MCP 服务的费用单独管理，不计入模型支出上限。

## 关闭会话

`McpClient::close` 显式删除有状态会话；服务不支持清理并返回 HTTP 405 时可以
容忍。关闭后，该客户端的全部 clone 都不能继续调用。
`Drop` 不会隐式发起异步网络工作。

## 扩展能力与验收

本文的基础 HTTP 接入不负责启动 stdio 进程、旧式 HTTP+SSE、OAuth 发现与交互
登录、elicitation、服务端发起的 sampling、资源获取、可恢复 SSE 或分布式会话
恢复。需要这些功能时，应阅读对应的独立接口：

- [stdio 与显式资源读取](mcp-extensions.md)。
- [受保护 SQL 的持久 HTTP 恢复](mcp-durable-recovery.md)。
- [OAuth 与 SSE 恢复（英文）](mcp-oauth-and-resumption.md)。
- [宿主审核的交互回调（英文）](mcp-host-interactions.md)。

基础 HTTP 接入的 bearer 凭据由宿主提供。某个测试服务通过验收，只证明对应
endpoint 和协议组合；接入实际服务时还需核对自身配置。

`tests/agent_mcp.rs` 使用本机 HTTP fixture，覆盖初始化、分页、会话头和认证、
UTF-8 被拆分的 SSE、工具结果、不支持的协商版本、拒绝重定向、有界响应、
错误不重试、租户身份及原生持久审批/恢复。测试不需要外部 MCP 服务凭据。
