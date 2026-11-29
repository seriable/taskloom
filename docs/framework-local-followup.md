# 本轮代码与本地验收

**中文** | [English](framework-local-followup.en.md) | [文档首页](README.md)

本轮补齐了可在现有环境中交付的实现，并保留失败和验收边界。当前仍是早期开源
预览版；**不能宣布整个 Goal、生产验收或与其他框架的全面对齐已经完成**。
完整机器记录见[本轮汇总回执](acceptance/framework-local-followup-20261129.json)。

## 已交付

| 改进 | 实现与实际验证 |
| --- | --- |
| 续租与失败定位 | 修复首次 heartbeat 在首次 poll 后重新等待一个周期的缺陷，600/700ms 受控实验从失败转为通过；增加有界任务阶段/SQL 续租诊断，保留原 TTL、失权拒绝和 fencing。见[稳定性说明](stability-diagnostics.md)。 |
| 真实模型业务场景 | 独立 v4 提供合法文档 ID、工单初始事实、输出结构与通用状态语义，原生 JSON 校验不自动修复。Qwen 8/8，17 次调用；40 元工单写一次，80 元工单拒绝且维持 pending。旧 v2/v3 失败不改写，见[已知问题回归](rust-known-regression.md)。 |
| 共享登录 | 加密 SQL session/pending/refresh、跨实例/新进程恢复、显式刷新代次、实时撤权、注销补全、宿主审核 JWKS CAS。默认登录 3 项、OIDC 6 项、共享 SQLite 10 项、真实 PostgreSQL 5 项通过。见[登录服务](login-service.md)及[组件回执](acceptance/browser-shared-local-20261129.json)。 |
| ANN 检索 | HNSW/IVFFlat 进入 SDK、App、CLI；显式建删索引、精确 OID/CAS、未知提交核对及 SQL intent。最终顺序验收 52/52；包含两算法 12,001 点与 App 同源纯语义路径。见[pgvector](pgvector.md)及[组件回执](acceptance/pgvector-ann-20261129-v1.json)。 |
| 跨项目入口 | 当前身份可读的注册项目目录、队列/额度概览、按项目进入原有操作；身份切换清除旧内容，Bearer 与 cookie 分开，SSO 刷新使用精确 generation。真实 SQLite/PostgreSQL 各 1 项、页面 6 组控制通过。见[跨项目工作台](project-console.md)。 |

没有新增全局身份管理写接口，也没有让某项目 Operator 获得其他项目权限。
默认 `[]`、核心 Rust 1.86、派发前预算预留、精确审批及未知效果不自动重放保持。
新增可选 Rust 结构体字段和 ANN 格式升级要求见[兼容矩阵](source-compatibility-matrix.md)。

## 合并验收

| 范围 | 实际结果 |
| --- | --- |
| Windows 完整 all-features/all-targets | 623 通过、0 失败、56 忽略 |
| Linux 首轮完整命令 | 267 通过、2 失败、5 忽略后停止；剩余目标当时未运行 |
| Linux 后续补验 | 原失败 ELF 的两项单独控制通过；其余目标新增 357 通过、0 失败、51 忽略；不据此改写首轮失败 |
| Linux 一次完整复验 | 626 通过、0 失败、56 忽略；105 个可执行文件前后 SHA 不变 |
| 最小核心库 | Windows Rust 1.99 / Linux Rust 1.86 分别 67 项通过 |
| Rust 1.86 | 两平台 all-feature/all-target 编译检查通过；后来新增的 MCP 测试探针在两平台另做目标编译检查 |
| 严格 Clippy / 格式 / rustdoc | 完整 Windows all-target `-D warnings` 与格式检查通过；新 MCP 探针另做严格 Clippy；本轮 159 项生产输入另通过严格公开 API 文档编译（非 doctest），见[rustdoc 回执](acceptance/source8-rustdoc-local-20261129-v1.json) |
| 新测试诊断探针 | Windows/Linux 各 5 通过、0 失败、2 忽略；控制保留原 panic，850ms 阻塞采到租约过期与调度延迟；安全采集 Linux 1 条接受、0 条拒绝 |
| 本轮 source8 源码包 | Windows/Linux 均使用 Rust 1.86 实际重建，各完成 31 个安装/业务命令；718 个源码文件逐项核对。见[独立安装回执](acceptance/source-package-local-20261129-v8.json) |
| source8 公共 CLI 一小时 | 3600.002 秒，720/720 任务各完成一次、0 失败；双副本项目目录/概览通过，六进程资源增长在冻结门槛内。见[独立运行回执](acceptance/source8-public-cli-local-20261129-v2.json) |
| 当前运行时 worker 滚动/回退 | Rust1.95 实际 old/new ELF；全局 3/3、SQLite/PG 各 13/13，共 26 次已知本地夹具请求；未知状态保持冷读。见[独立回执](acceptance/source8-rolling-local-20261129-v1.json) |
| 当前生产输入的历史 SQL 迁移/备份回退 | Windows Rust1.99 实际重编译 schema1/2/3，52 条命令、4 个关键状态场景通过；schema1 quota 两项 unsupported，所有 admission closed。见[独立回执](acceptance/source8-history-local-20261129-v1.json) |
| 当前 CLI 的真实 TCP/容量控制 | 新配对前置滚动后 7/7；16 个健康任务各一次，另 1 个故障样本安全停止、业务成功 0、新增派发 0；镜像 helper 4 项拒绝控制通过。见[独立回执](acceptance/source8-network-local-20261129-v1.json) |
| 最新 source9 完整源码包 | 包含运维 helper 修复和测试的 726 文件归档；Windows/Linux Rust1.86 实际重建，各 31 个安装/业务步骤。见[独立安装回执](acceptance/source-package-local-20261129-v9.json) |

首轮 Linux 两项分别在持久 MCP 的 pending/create 阶段报告 owner 不可用，均
拒绝继续网络派发。其原因仍为 **unknown**：原现场没有足够的 SQL/阶段/调度/时钟
样本，不能把同 ELF 复验通过或并发编译的时间重叠当作归因。历史 600/700ms、
原 2 秒超时及一次 Windows session Conflict 也没有被本轮追认为已确定原因。
[新增测试诊断回执](acceptance/mcp-linux-diagnostics-20261129-v2.json)保留原日志/ELF 身份；
新探针是测试专用，不改变生产代码、700ms TTL、原断言或重试。

完整回归绑定同一份 159 项生产输入。随后增加的两个 Rust 测试文件/采集器改动
单独封存并在两平台验收；不会把旧完整命令说成执行了后来增加的测试。
56 个 ignored 仍是 ignored，显式 PostgreSQL/容器控制另列，不补填成通过。
普通 CLI 与测试 harness 分开记录；共享 build 输出曾被不同 feature 覆盖，最终
独占重编并封存普通 CLI，单独通过两项冷配置/索引检查。

source8 为本机独立冻结的私有候选 `d52acc83df9822db4529395f01419957513c97c9`，
其 159 项生产输入与上述完整回归一致。两平台安装均以离线模型验证证据报告、
精确审批、一次业务写入、拒绝控制及零派发冷回放；使用已安装工具链与显式缓存，
不代表无依赖空机器或真实模型验收。安装回执和后来新增的运行控制脚本在归档外，
不冒充归档内文件；候选 commit 也不代表已推送或维护者签名。

新一小时验收使用 `taskloom service-serve`、2 用户/2 项目/2 API/4 worker，
p95 65.992ms，实际 running/open 峰值每项目 1；它是单机离线低速控制，不能
推导饱和容量、真实模型吞吐或长期生产 SLO。首次 PG 启动准备失败另存且未派发
任务。环境过滤的静态 init 例外、原始分母和资源样本边界见[操作说明](four-area-operations.md)。

当前生产输入还单独通过[共同 worker 契约的滚动/回退](same-schema-rolling.md#本轮-source8-运行时的独立复验)。
它保持原 schema3、old/new 实际冻结 binding、SIGINT/SIGTERM 和未知不自动恢复门槛，
不覆盖 API/SSO 控制面或任意新旧可选能力共存。历史 SQL 迁移/完整备份回退也有
独立当前源码复验：4 个关键状态场景通过，schema1 quota 两项 unsupported，所有
目标保持关闭，详见[历史迁移范围](HISTORICAL_SCHEMA_MIGRATION.md)。灾备、
Kubernetes/Keycloak 和更早迁移记录继续保留原候选身份；不自动认证新可选状态。

当前 CLI 的[真实 TCP 断连与容量演练](network-capacity-drills.md#当前生产输入的独立配对复验)
也有独立配对复验；实际 epoch 1→2、未知预算保留、安全停止与 16 个健康完成任务
分别计数，不合并为 17 次业务成功。原镜像内容 pin 保持，夹具工具改用规范引用
查找后按已验证 image ID 运行；4 项拒绝控制与真实正向流程均通过。这项 Python
运维修正及其测试在旧 source8 归档外，不改变上述 159 项生产输入。

后续 source9 已把这项 helper 修复、4 项拒绝测试和 CI 检查一并封入完整源码包，
并重新完成双平台 Rust1.86 安装。其 commit 为
`eff26b652c7bbc8378b34a4fcc44a8aa937483fc`，726 个文件、159 项生产字节不变。
各运维回执仍按自己的实际源码/二进制/编译器记录；source9 安装没有重算那些命令。

## 仍未完成

- 上述历史及本轮首轮失败的因果定位；新采样帮助后续捕获现场，不补造历史证据。
- 真实组织 IdP、云账号/工作负载身份、生产 TLS、多物理机和长期生产 SLO。
- 独立人工评分和未见资料的通用效果验证；v4 是已知问题回归，其他框架未按 v4 再测。
- 高维/百万级检索。12,001 点使用合成二维向量，仍受 4M values 和文件上限约束；
  已保留稀疏分布下 HNSW 漏召回，近似索引不保证精确召回，也不做隐藏 exact fallback。
- 本轮改动的 GitHub/注册表发布。代码、source9 包及双平台安装回执已在本地，未推送；
  source8 一小时与共同 worker 契约滚动另有独立回执；此前 Kubernetes/Keycloak、
  更早历史迁移、灾备与旧一小时记录保持其原源码身份，不自动认证本轮新增能力。

测试使用的共享 PostgreSQL 夹具已恢复为本轮开始前的停止状态，测试数据与失败诊断
保留；Linux 缓存镜像已卸载。未删除其他工程的 cache/target，未创建收费基础设施。
