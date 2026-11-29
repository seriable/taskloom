# 显式云身份交换与刷新

这是 2026-11-29 四项改进批次的新合同，不改写上一批验收结果。
启用 `native-credentials`；默认 feature 仍为空，Rust 1.86，不引入云厂商 SDK。
所有来源在 `NativeAuthConfig` 明确选择，经现有
`provider.options.credentials` 或 `NativeProvider::with_auth` 接入。

每个 provider 只使用指定来源，不在失败后尝试其他账户/来源。配置中的区域、
account/role、tenant/client、issuer/audience、来源位置、目标 resource 和身份服务
端点参与来源身份，进入 provider cache namespace 及已有冻结配置合同；密钥值不
写入该身份或运行快照。文件/环境变量值可轮换，改变来源或身份须创建新运行。
`environment_names()` 只列出明确引用的环境变量名，不读取环境或文件。

## AWS STS AssumeRole

```json
{
  "type":"aws_assume_role",
  "region":"us-east-1",
  "role_arn":"arn:aws:iam::123456789012:role/team/ReviewedRole",
  "session_name":"taskloom-reviewed",
  "source":{"type":"shared_file","path":"/run/secrets/aws-credentials","profile":"reviewed"},
  "external_id_env":"TASKLOOM_AWS_EXTERNAL_ID"
}
```

source 也可为 `{"type":"environment"}`，只读取标准 access/secret/session 三项
环境变量。单次以 SigV4 签区域 STS 的 `AssumeRole` Query POST，使用服务 `sts`，
显式 role/session/external ID，固定请求 3600 秒。返回的 account/assumed-role/session
必须匹配目标；有界 XML 拒绝 DTD、实体和重复关键字段。派发 Bedrock 时改用获取
的临时 session 凭据，仍签真实完整模型请求。来源值变化或距过期不足 60 秒时
重新获取；刷新失败拒绝派发。支持明确的 aws/aws-cn/aws-us-gov role ARN；不是
任意 role chain、默认链发现或自动重试。源临时凭据的续期仍由宿主管理。

## AWS SSO

```json
{
  "type":"aws_sso",
  "region":"us-east-1",
  "sso_region":"us-east-1",
  "account_id":"123456789012",
  "role_name":"ReviewedRole",
  "start_url":"https://reviewed.awsapps.com/start",
  "token_file":"/run/secrets/reviewed-sso-cache.json"
}
```

宿主提供已完成登录的标准 token cache JSON：`startUrl`、`region`、`accessToken`、
`expiresAt`；需要续期时还须有 `refreshToken`、`clientId`、`clientSecret`、
`registrationExpiresAt`。start URL/region 必须与配置一致。有效 access token 用于
区域 SSO portal 的精确 account/role `GetRoleCredentials`；到期时先使用区域 OIDC
`CreateToken` 的 refresh_token grant，然后再获取 role session。派发模型时使用
session SigV4，token 不进入模型 body。缓存克隆实例共享，文件轮换失效缓存。

这不是交互式登录或 device authorization。客户端注册过期时要求宿主重新登录，
不会打开网页、执行 AWS CLI 或改选 profile。刷新 token 的轮换仅保存在当前认证
实例内，不写回输入文件；跨进程重启需要宿主维护可用的 SSO cache。失去有效
refresh token 时拒绝执行，不能将当前进程缓存称为持久登录服务。

## Google JWT workload identity

```json
{
  "type":"google_external_account",
  "audience":"//iam.googleapis.com/projects/123456789/locations/global/workloadIdentityPools/pool/providers/provider",
  "subject_issuer":"https://issuer.example.com",
  "subject_audience":"reviewed-workload",
  "subject_token_source":{"type":"file","path":"/run/secrets/subject.jwt","format":{"type":"text"}},
  "impersonation":{"service_account":"reviewed@project.iam.gserviceaccount.com"}
}
```

subject source 也可为明确的 `environment {variable}` 或
`file {path, format:{type:"json",field:"selected_token"}}`。标准 STS token exchange
使用固定 JWT subject_token_type、显式 workload provider audience 和 cloud-platform
scope；可随后向精确服务账户的 IAM Credentials `generateAccessToken` 交换 token。
不根据回应动态选择账户，不默认 impersonate 其他身份。

`NativeAuthConfig::google_external_account_from_adc(path, issuer, subject_audience)`
显式导入标准 `external_account` ADC 的 JWT file/text/json 子集，读取一次并生成
冻结配置。`token_url`、`credential_source.file/format` 和可选
`service_account_impersonation_url` 经同样校验；拒绝 URL、executable、metadata 和
AWS subject 来源。重新导入发生变化的 ADC 会形成新配置，不能悄悄改变旧运行。

本地检查 JWT 的结构、非 none 算法、issuer/audience、exp/nbf，只是发请求前的
身份路由一致性检查。**本功能没有配置本地 JWT 验签信任根，不能把本地解析称为
密码学认证。** 真正的签名验证和 issuer/provider 信任由 Google STS 执行；未经
真实云账号验收，不能声称真实 issuer 信任已通过。测试使用真实 RSA 签名 subject，
并在 HTTP fixture 观察后独立验签，证明请求传递完整性，不替代云端信任配置。

## Azure Entra

```json
{
  "type":"azure_entra",
  "tenant_id":"11111111-2222-3333-4444-555555555555",
  "client_id":"aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
  "resource_host":"reviewed.openai.azure.com",
  "credential":{"type":"client_secret_environment","variable":"AZURE_CLIENT_SECRET"}
}
```

采用 tenant 的 v2 token endpoint，client_credentials grant，固定
`https://cognitiveservices.azure.com/.default` scope。另一种 credential 为
`federated_assertion {source, issuer, audience:"api://AzureADTokenExchange"}`，source
使用上面的 file/environment 类型。assertion 的本地 issuer/audience 检查同样不
冒充验签；签名、client 的 federated identity 配置与 tenant 权限由 Entra 验证。

获取/到期后重新申请 access token，通过 Authorization Bearer 发送到配置的精确
Azure OpenAI resource host；不发送 api-key。Azure deployment/api-version/model
绑定规则保持。尚不支持 managed identity、交互授权、证书 client assertion、
自动 tenant/resource 发现及主权云地址；这些都不会自动 fallback。

## 网络、刷新与验收边界

身份服务地址限定为对应区域 STS/SSO、Google STS/IAM、固定 tenant 的 Entra 官方
HTTPS 精确端点；模型地址也限定为原区域/平台或精确 Azure resource。测试可显式
指定 loopback 端点，仍拒绝嵌入凭据、fragment/query 和远端任意替代地址。禁止
metadata、命令、代理和重定向；每次身份请求 30 秒，回应最多 256 KiB，无原始
错误 body 回显。所有认证头标 sensitive。没有模型生成重试，也不修改审批权限。

缓存是进程内 single-flight，提前至少 60 秒刷新；来源值改变使旧缓存失效。
subject 来源自身不再有效时拒绝复用衍生 token。身份交换是额外 HTTP 调用，模型
派发仍遵守现有预算预留/unknown 规则；身份失败不会伪造零用量或替换计费账户。

`tests/native_identity_exchanges.rs` 覆盖实际 loopback HTTP、独立 STS 请求 SigV4
核对、返回 role/account 绑定、SSO refresh/portal、JWT 传递验签、精确 SA
impersonation、ADC 导入、来源轮换、Entra 两种来源与 Bearer 生成、提前刷新、
错误脱敏及拒绝分支。真实 AWS/GCP/Azure 账号、组织策略、IAM、SSO 登录、issuer
信任和配额全部仍为待外部验收，不能用 fixture 勾选生产兼容。

```console
cargo test --features native-credentials --test native_identity_exchanges
cargo test --features native-credentials --lib native_providers::auth
```
