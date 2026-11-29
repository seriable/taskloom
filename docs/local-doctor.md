# 零派发本机自检

`config-check FILE` 继续只审阅静态声明。新增 SDK `app::local_doctor(&config)`
与 CLI `doctor [FILE]` 检查明确配置的本机前置条件，不创建目录、不读凭据文件、
不执行程序、不启动 Docker/MCP、不连接 SQL 或外部服务，不发送模型请求。

```console
taskloom doctor reviewed.json
taskloom --config reviewed.json doctor
```

| 范围 | 实际检查 | 保持未验证 |
| --- | --- | --- |
| static | schema/配置/已声明工具、必要 feature、单价与费用上限 | 实际模型版本、服务权限、业务效果 |
| local | 已验证名称的环境变量是否非空；配置目录/程序的文件系统元数据；Unix 执行位；本地 hybrid 索引文件存在性 | secret 内容有效性、可写/锁/fsync、可执行文件真实性和兼容、索引正文/语料绑定、已安装 skill trust、云身份文件/cache |
| external | 列出配置涉及的服务、数据库或 sandbox 后续验证动作 | endpoint/TLS/账号/模型参数、schema/dataset、Docker 引擎/镜像、真实云 token 交换 |

结果为 `passed`、`blocked` 或 `unverified`，每项提供固定 code、配置字段或合法
环境变量名、下一步 action。CLI 遇到 blocked 返回非零并保留结构化 JSON；无
blocked 时可正常退出，但 `unverified` 仍不等于就绪。`execution_ready` 始终为
null，因为本入口刻意不执行实际启动/外部验收；`local_prerequisites` 也保留无法
无副作用证明的文件访问状态。

新配置的 state_dir 尚不存在会显示 blocked，需宿主明确准备目录。doctor 自己
不会借检查创建目录或锁。元数据检查使用宿主文件系统语义；不是 OS 文件沙箱，
不证明网络挂载的隔离或文件检查后不发生变化。报告中的零 network_requests 指
应用协议派发，不是对宿主文件系统驱动的网络行为认证。

输出不含环境变量值、绝对路径、endpoint、prompt、工具参数或原始校验错误。
不合法或不可读取配置也只返回固定失败 code；需要私下核对具体配置时再运行
`config-check`。配置与文件检查具有时间窗口，后续实际启动仍执行原完整验证。
默认加载入口保持先 validate，doctor 使用同一有界读取/路径解析，但将静态
拒绝变成结构化报告；没有把不合法配置用于执行。

```console
cargo test --locked --features app --test app_doctor
```

测试包含实际 loopback 零连接、缺 key/程序定位、存在的受控程序未执行（随后
正控制确实生成 marker）、不创建 state，以及冷运行差异比较。独立新回执绑定
本次源码与日志，不覆盖旧 v5 结果，也不声称真实云身份或模型兼容通过。
