# 官方 Keycloak 的本机软件互操作验收

`examples/operations/keycloak_local_accept.py` 用真实 Keycloak、已审阅的 Taskloom
二进制和独立 SQLite 验证登录、会话、scope 与本地撤销。它不重新构建或修改
运行时，不使用云模型，不等同于用户组织 IdP、生产 TLS 或真实 GUI 浏览器验收。

本 profile 固定 Keycloak **26.8.2**（官方 2026-11-05 release）：

```text
quay.io/keycloak/keycloak@sha256:7e66a96e4739239070aeaf72e4c5decf0f7f682cfc725b9f7ea2b336eaba38b3
Linux amd64 manifest: sha256:75b5c435a83b530caba5923922f93d47b2e3f8b4ad9e79200581122996653e55
```

需 Python 3.10+、明确已安装的 `cryptography`（本次49.0.0）和本机 Docker Linux
engine。工具不安装依赖、不登录 registry、不自动拉取镜像；调用者先按可信来源
核对并缓存上述精确内容。显式选择本机 `npipe://` 或 `unix://` endpoint，工具
使用自己的空 Docker client 配置及 `--pull=never`，不发现 registry 凭据、切换
context 或修改 daemon/proxy/DNS。镜像来源可以由宿主显式选择已缓存的镜像仓库
别名，但内容 digest 必须相同，来源须另记。

调用者应从独立审阅记录取得每个二进制、Docker 与运行中 Python 的 SHA-256，
再明确指定源码 commit。源码身份是调用者提供的构建关联，不是工具从二进制
反推源码；最终应同时保留已有 source/binary 构建见证。

```powershell
python examples/operations/keycloak_local_accept.py `
  --output D:/private/keycloak-accept-NEW `
  --taskloom D:/reviewed/taskloom.exe --taskloom-sha256 TASKLOOM_SHA256 `
  --admin D:/reviewed/multiuser_host.exe --admin-sha256 ADMIN_SHA256 `
  --docker C:/reviewed/docker.exe --docker-sha256 DOCKER_SHA256 `
  --python-sha256 PYTHON_SHA256 --cryptography-version 49.0.0 `
  --source-commit REVIEWED_COMMIT `
  --image quay.io/keycloak/keycloak@sha256:7e66a96e4739239070aeaf72e4c5decf0f7f682cfc725b9f7ea2b336eaba38b3 `
  --docker-endpoint npipe:////./pipe/dockerDesktopLinuxEngine `
  --keycloak-http-port 0 --keycloak-https-port 0 --taskloom-port 0
```

示例中的路径与 SHA/commit 是待替换值。Linux 使用对应本机二进制和显式
`unix:///var/run/docker.sock`。端口0表示明确选择临时 loopback 端口；也可给出
三个不同的本机端口。输出目录必须不存在，父目录已存在。运行前应核对本机
余量；本次容器限制1CPU/1GiB，不应与耗尽资源的性能试验混跑。

## 真实软件路径及限制

- 在私有输出生成临时测试CA/localhost证书。仅测试HTTP客户端显式信任该CA，
  不改系统信任。Keycloak真实HTTPS前端负责表单和Secure cookie；没有重写
  URL、关闭证书验证或手动放宽Secure-cookie规则。
- Keycloak canonical issuer 是该HTTPS前端；Taskloom的 token endpoint 与
  callback 使用已配置的127.0.0.1 HTTP开发合同，显式
  `allow_http_loopback_for_tests=true`。这不是完整生产HTTPS部署验收。
- 创建独有 realm、注册固定callback的public S256 client及dummy用户，实际
  走授权码+PKCE表单。实际Keycloak拒绝错误verifier，Taskloom核验真实签名、
  issuer/audience/jti/nonce及宿主subject映射；不伪造JWT或补造claim。
- JWKS从固定可信测试端点取得。宿主仅把RS256签名key的同一
  `kid/alg/use/kty/n/e`投影为冻结公钥配置，保留原wire、完整JSON及投影SHA。
  去掉证书附加元数据不改变签名key；此自选pin不建立组织信任。
- 检查错误浏览器绑定/不匹配state、callback重放不再换码、本地opaque会话、
  CSRF/Origin、两个subject各自SQL scope、reader不能submit、membership即时
  变更、local-token revoke、logout204、unmapped subject拒绝和disabled user失权。
  HTTP自动化遵守CookieJar的Secure规则，但没有认证GUI浏览器SameSite/CORS行为。
- 用真实计数loopback provider及SQL jobs见证零模型请求/零任务，不把权限拒绝
  当成完成业务。ID token若缺当前必需jti，保留unsupported/未运行，不放宽规则。

`multiuser_host`只执行真实SQL身份管理；OIDC服务由 `taskloom service-serve`
挂载，不把旧示例的普通`serve`误当支持browser login。

## 私有输出与清理

dummy账户、临时密码、CA/private key、Token、授权码、Cookie、JWKS、H2数据库、
SQLite、HTTP trace和原始log只写新输出的 `private/`。POSIX目录使用私有权限，
Windows沿用宿主私有目录ACL；不要把该目录作为开源制品或发送给评审者。

只启动 `taskloom-goal-idp-*` 且带独有owner label的容器，记录精确ID/cidfile；
结束前再次核对ID与label，只停止/删除自己容器，保留D盘数据库与logs。不停止
其他容器、不删除镜像/cache、不修改已有数据库。仅终止自己创建的Taskloom PID。
Windows这里不声称证明graceful SIGTERM。

`public/interop-receipt.json`记录执行结果、未运行分母、源码关联、二进制/工具
SHA及私有证据文件hash；`cached-image-identity.json`记录实际缓存内容。失败或
unsupported返回非零。发布前仍需检查脱敏边界，不能将私有原文目录一起公开。

本次source6软件的D脚本历史v1–v3保留测试CA格式、CookieJar复制和logout预期
等harness失败/not_run；v4的成功不会抹去旧结果。公开参数化入口须用独立新目录
重新运行，结果另行绑定，不因D脚本已通过而自动认证此入口。

本机软件互操作成功后，实际组织IdP配置/信任、真实用户授权、生产TLS代理、
GUI浏览器、远端logout/refresh传播、公钥轮换和跨副本会话仍需各自环境验收。
