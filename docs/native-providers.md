# 原生 Provider 协议

新增 `NativeProvider`（`openai` feature）和应用配置 `provider.type = native`。
这些是单次、无隐式生成重试的协议适配器，可显式启用原生流式；GatewayTransport 继续负责
价格、预算持久预留、失败分类、并发和不确定用量。真实云账号兼容尚未验收。

```json
{
  "provider": {
    "type": "native",
    "protocol": "responses",
    "base_url": "https://api.openai.com/v1",
    "key_env": "OPENAI_API_KEY",
    "namespace": "reviewed-account-project"
  },
  "model": "HOST_SELECTED_MODEL",
  "output_tokens": 2048
}
```

这是配置片段，还须提供与实际账号一致的价格和显式生成预算。CLI/API
配置审阅不读取密钥、不联系服务；UI提供原生协议选择。工具仍来自宿主
注册表，服务返回的函数名/参数不能授予权限。

| protocol | base_url | 认证/边界 |
| --- | --- | --- |
| `responses` | 到 `/v1` | Bearer；`store:false`、不使用 previous_response_id、只接受宿主函数工具，不启用服务端 built-in tools。 |
| `gemini` | 到 `/v1beta` | `x-goog-api-key`；模型名为单个 identifier，工具调用保留 correlation。 |
| `vertex` | 到 `/v1/projects/PROJECT/locations/LOCATION/publishers/google` | 预发 Bearer 或显式 ADC 文件刷新；不访问 metadata endpoint 或执行 gcloud。 |
| `bedrock` | `https://bedrock-runtime.REGION.amazonaws.com` | Bearer 或显式 AWS env/shared-profile SigV4；不自动调用 STS/SSO。 |
| `azure` | 完整 `/openai/deployments/DEPLOYMENT/chat/completions?api-version=VERSION` | `api-key`；`model`须与显式 deployment一致，按这个冻结身份配置价格；不自动发现部署或改 api-version。 |

HTTPS强制，HTTP仅loopback允许。没有跟随重定向、URL内凭证、自动fallback
端点或原始响应错误体回显。请求/响应有独立字节上限；reported usage在
无效工具参数、拒答和截断时仍进入网关核算，缺失usage保持未知。

目前范围是文本生成和原生函数工具往返；Gemini/Vertex 另有原生 embedding。
图片、seed 和未支持的 provider 专属结构明确拒绝，不会默默降级。Responses
reasoning/encrypted、Gemini/Vertex thoughtSignature 默认拒绝；显式启用后
有界保存并原样回传，不能称所有推理模式和参数兼容。
Bedrock结构化JSON/schema在typed任务路径暂拒绝，
可使用Text协议和宿主校验；不假装所有模型都有同一JSON能力。

Azure、Gemini、Vertex、Bedrock实际账号的权限/配额/区域、模型版本、
token刷新和参数差异，必须在部署者环境另行验收；本地loopback协议测试
不能替代真实账号。参考 `tests/native_providers.rs` 的实际HTTP请求、
拒答/截断/未知block/usage/鉴权/重定向回归。

## 原生流式与推理续接

SDK 单次文本调用通过 `Provider::complete(request, Some(Streaming { ... }))` 开启：
Responses/Azure/Gemini/Vertex 使用 SSE；Bedrock 使用有 CRC 校验的 AWS event-stream。
`NativeProvider::with_streaming_turns(true)` 让 durable runtime 使用同一原生流式请求；
SDK `NativeProvider::converse_stream` 还允许指定 provisional 文本回调和 idle timeout。
回调文本尚未验证，不能作为最终答案或工具授权。工具参数片段只在完整终止、聚合与
schema/history 校验后交给原运行时，不在流中执行。原有 dispatch 前预算预留不变。

HTTP 生成请求最多 2 MiB、整个返回流最多 4 MiB；非法 UTF-8、CRC 错、缺少终止标记、
不支持的事件/内容和超时均拒绝。已经报告的用量在协议拒绝时仍传回核算；未报告的
用量继续保持未知，不自动退款或重放。取消 future 会关闭本次请求，不证明远端已停止计费。

```json
{
  "type": "native",
  "protocol": "responses",
  "base_url": "https://api.openai.com/v1",
  "key_env": "OPENAI_API_KEY",
  "namespace": "reviewed-account-project",
  "options": { "streaming": true, "reasoning_state": true }
}
```

`reasoning_state` 仅支持 Responses/Gemini/Vertex。Responses 显式请求
`reasoning.encrypted_content` 且保持 `store:false`，不使用 previous_response_id；
Gemini/Vertex 保存原始 assistant parts（含 thoughtSignature）。续接状态绑定原协议、
endpoint、model 和可见文本/工具参数，最多 256 KiB；改模型/端点、禁用选项或修改工具
参数后不能复用。其他 adapter 遇到此状态会拒绝，不能静默丢弃。

Gemini 未提供 functionCall.id 时，宿主从当次历史派生稳定的本地关联 ID，
后续轮次的相同操作不会复用旧 ID。原始带签名 functionCall 不添加合成字段；
回传 functionResponse 时也不伪造远端未提供的 ID。

状态属于检查点中的私有模型数据，不作为系统指令、权限、普通输出或遥测上传。
原始 run 导出/文件备份仍含此状态，应按私有会话处理；没有宣称磁盘加密。
旧 JSON 在状态为 None、options 为默认时保持原序列化；Rust `AssistantTurn` 结构体
字面量需新增 `provider_state: None` 或 `..Default::default()`，`AppProvider::Native`
字面量需增加 `options: Default::default()`。最小 AgentTask 接口不受影响。

云认证配置及刷新边界见 [标准云凭据](native-credentials.md)。本轮 wire fixture 验收
覆盖协议、分片、工具、续接和拒绝路径；实际 AWS/GCP/Azure 账号、区域、配额和模型
兼容仍需部署者的对应环境验收。
