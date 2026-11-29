# 原生云凭据与刷新

启用 `native-credentials` feature 后，`NativeProvider::with_auth` 可以使用显式
AWS SigV4 或 Vertex ADC。最小默认 feature 仍为空；静态 key/Bearer 构造器继续可用。

应用/CLI 也需要显式编入这个 feature，已有只启用 `app` 的二进制不会自动获得云凭据能力：

```console
cargo build --locked --features app,native-credentials --bin taskloom
```

```rust,no_run
use taskloom::native_providers::{
    auth::NativeAuth, NativeProtocol, NativeProvider,
};

# fn main() -> Result<(), taskloom::gateway::ModelError> {
let auth = NativeAuth::aws_environment("us-east-1")?;
let provider = NativeProvider::with_auth(
    NativeProtocol::Bedrock,
    "https://bedrock-runtime.us-east-1.amazonaws.com",
    auth,
)?;
# let _ = provider;
# Ok(()) }
```

AWS 环境来源只读取 `AWS_ACCESS_KEY_ID`、`AWS_SECRET_ACCESS_KEY` 和可选
`AWS_SESSION_TOKEN`。每次派发重新读取；任一必需项缺失或临时 token 非法时拒绝。
`aws_shared_file(region, path, profile)` 只读取指定 UTF-8 INI 文件的指定 section，
支持相同的三项字段以及可选 RFC3339 `expiration`。过期或距到期不超过 60 秒的
文件凭据拒绝派发，部署者可原子替换该文件来轮换凭据。它不自行向 STS 请求新凭据。

SigV4 对实际 HTTP POST 的完整路径、payload SHA256、区域、日期、session token
和必要头部签名。Bedrock 使用服务名 `bedrock`；非本机地址必须匹配显式区域的
`bedrock-runtime.REGION.amazonaws.com` 或中国分区域名。编码的 ARN/model 路径
保留 SigV4 默认双重 URI 编码。不会把签名身份用于任意用户提供的远端主机。

Vertex 使用 `NativeAuth::vertex_adc(path)`；`vertex_adc_from_env()` 只读取明确的
`GOOGLE_APPLICATION_CREDENTIALS` 文件路径，不扫描其他本机目录。支持两种标准 ADC：

| ADC type | 获取方式 |
| --- | --- |
| `authorized_user` | 以 `client_id` / `client_secret` / `refresh_token` 执行 OAuth refresh-token grant |
| `service_account` | 用文件中的 PKCS8/PKCS1 RSA 私钥签 RS256 JWT，cloud-platform scope，执行 JWT-bearer grant |

token 端点限定为 `https://oauth2.googleapis.com/token`，本机 loopback 仅用于显式
测试夹具。不会跟随重定向、使用代理、访问 metadata server 或执行外部命令。
模型端点也限制为 `aiplatform.googleapis.com` 或区域性的
`REGION-aiplatform.googleapis.com`，拒绝向任意代理/自定义远端主机发送刷新得到的 token。
token 缓存由克隆的认证实例共享，至少提前 60 秒刷新；文件内容改变会使缓存失效。
刷新失败拒绝模型派发，不复用失效 token，也不偷偷重发原始模型请求。
Vertex generation、streaming 和 embedding 共用这条认证路径。

所有文件最多 256 KiB；OAuth 回应最多 64 KiB、30 秒超时。错误不包含原始回应、
文件内容、URL 内凭据或 token；认证头标为 sensitive。token refresh 是额外的认证
HTTP 请求，不是模型调用；生成请求的预算预留和未知用量仍由原网关合同处理。

`NativeAuthConfig` 是只含来源位置的 serde 配置：

```json
{"type":"aws_shared_file","region":"us-east-1","path":"/run/secrets/aws-credentials","profile":"reviewed"}
```

其他来源为 `{"type":"aws_environment","region":"us-east-1"}`、
`{"type":"vertex_adc","path":"/run/secrets/adc.json"}`、
`{"type":"vertex_adc_environment"}`。`validate()`、`build()` 和 `resolve()`
不读取凭据、不联网；首次真实请求才解析来源。`identity()` 对来源种类、区域、
path/profile 做非秘密哈希，进入 provider cache namespace；密钥/token 不进入身份。
部署者仍须用原项目 namespace 明确绑定账户/计费项目，不能靠替换文件偷换运行合同。

应用配置保留 `provider.type = native`，通过显式 options 启用认证来源：

```json
{
  "provider": {
    "type": "native",
    "protocol": "bedrock",
    "base_url": "https://bedrock-runtime.us-east-1.amazonaws.com",
    "namespace": "reviewed-aws-account-project",
    "options": {
      "streaming": false,
      "reasoning_state": false,
      "credentials": {"type":"aws_environment","region":"us-east-1"}
    }
  }
}
```

这是片段；仍须显式配置模型、价格和预算。cloud credentials 与 `key_env` 互斥，
采用 cloud 来源时省略 `key_env`。配置审阅只检查来源结构，不探测云账号。

本轮新增显式 STS AssumeRole、已有 AWS SSO 登录缓存的获取/刷新、Google
JWT external_account/workload identity 与精确服务账户 impersonation、Azure Entra
client-secret/federated assertion 获取及刷新；详见[身份交换合同](native-identity-exchanges.md)。
仍不实现完整 AWS 默认凭据链、credential_process、ECS/EC2 metadata、交互式 SSO 登录、
Google AWS subject/executable/URL 来源、Azure managed identity，也不自动采用 ADC
`quota_project_id`。不能以这些明确子集宣称全部云登录方式兼容。
服务账户私钥、SSO cache、client secret 和 refresh token 必须由宿主安全管理。

本地验收覆盖独立 botocore SigV4 对照向量、真实 RS256 验签、带 token 的实际
Bedrock HTTP 请求、ADC 并发缓存/文件轮换、Vertex generation/embedding、认证失败
脱敏和未发送模型请求。`tests/data/native-adc-test-rsa.json` 包含公开的测试专用密钥，
不对应任何真实账户。真实 AWS/GCP 账号、IAM/组织策略和配额仍需部署环境验证。
另有 `tests/native_bedrock_stream.rs` 的实际 chunked HTTP 二进制流控制：跨 HTTP
chunk 的工具参数汇聚、CRC/不完整帧/错误 MIME 拒绝、terminal usage 前后断连，
以及从实际请求字节独立核对 SigV4 必须签 `converse-stream` 路径；同文件还覆盖
ADC 刷新后向 Vertex 的精确 `streamGenerateContent?alt=sse` 发送 Bearer。

```console
cargo test --features native-credentials --lib native_providers::auth
cargo test --features native-credentials --test native_credentials
cargo test --features native-credentials,runtime --test native_bedrock_stream
```
