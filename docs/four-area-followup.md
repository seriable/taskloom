# 四项改进的后续验收（v6）

本轮继续完成了初次交付审计发现的本地缺口。Goal仍进行中：真实云身份、用户组织
IdP、独立人工判断、多机与长期生产SLO，以及历史短TTL失败归因，分别保留未验收。
[v5交付](four-area-delivery.md)与其回执保持原身份，不能把旧源码的结果改写为新源码。
本轮[源码绑定的汇总回执](acceptance/four-area-followup-local-20261129.json)另存，
包含原始失败、独立组件身份、后续补验、清理和仍未验收项目。

## 已补齐的实现

- [来源授权迁移](source-authorization.md)：同dataset的精确旧journal/manifest与
  revision计划；更换或撤销最后一个来源；保留既有资料转manual；旧watch失权；
  未决更新拒绝迁移；64条审计不截断。SQL同事务验证source与index两份owner。
- [普通run比较](run-comparison.md)：未录制、失败或待审批运行的状态、错误阶段、
  预算unknown与权限指纹差异；冷CLI不初始化模型/工具。
- [本机doctor](local-doctor.md)：配置、必要feature、环境名称、程序/目录元数据和
  后续动作，零派发；外部服务与文件运行时访问保持未验证。
- [评分profile v2](rust-evaluation-profile-v2.md)：在构建及每次派发前验证冻结的
  数据、评分/提示/工具合同、controller/helper/adapter/锁与上游pins；调用者给外部
  pin。变更拒绝，not_run/失败/unknown仍留分母；原v1结果不追认为已做新预检。
- [真实历史状态迁移](HISTORICAL_SCHEMA_MIGRATION.md)：由实际旧schema1/2二进制
  创建SQLite/PG旧库；停机显式升级3，旧端拒绝新schema；完整备份回退并保留最新
  拒绝、会话、身份撤销、unknown工具和预算。schema1缺项目quota的门槛仍拒绝，
  所有恢复目标均未开放服务。
- [人工评审准备](human-review.md)：32条实际模型回答的匿名私有包、明确rubric、
  外置mapping与导入完整性控制。尚无实际人工评分，不由agent代填。

## 已运行的检查

| 检查 | 实际结果 | 限制 |
| --- | --- | --- |
| Windows全features/all-targets | 601通过、0失败、42忽略 | ignored不算通过；本轮显式PG项另列 |
| Linux全features/all-targets | 同源码复验604通过、0失败、42忽略 | 首轮流式缓存测试Deadline(2s)失败仍保留；同原ELF3次控制通过不解释原失败原因 |
| 核心/MSRV | Windows/Linux Rust1.86全features/all-targets检查通过；Linux1.86核心库64项通过 | Linux仅`--lib`64项，与Windows最小feature总84项范围不同；缓存镜像来源/信任限制另记 |
| 源码包安装 | Windows1.86/Linux1.95，business完整案例与冷回放通过 | 显式可信工具链/缓存，不宣称没有依赖的空机器离线构建 |
| 来源迁移 | 文件/SQLite默认5通过；真实PG另1通过；peer fence3通过 | corpus/index/journal无跨对象事务 |
| pgvector实际TCP | 最终source6强制重编后，提交前断连与提交后确认丢失2项通过 | 独立于全量命令的ignored分母；真实loopback PG，云PG/TLS/长期容量另验 |
| 历史schema迁移/回退 | SQLite/PG×真实schema1/2，共4项关键状态控制通过 | schema1项目quota unsupported2；所有admission closed；无跨schema热升级 |
| 新profile原生流程 | Windows三框架24/24 fixture；故障8通过/1失败/3未知 | Swiftide未在该新campaign运行；原v1四框架结果保留；fixture不代表模型质量 |
| 同profile后续Linux原生流程 | Swiftide/Taskloom质量16/16；故障5通过/1失败/2未知 | 独立campaign共24行；初轮缺包24项未运行另存；不和Windows结果混为同平台排名 |
| [真实本机Kubernetes公开CLI](local-kubernetes-acceptance.md) | 新独立集群应用17/17、Helm6/6、阶段10/10；四Pod新ELF实际核对 | 单一物理机kind；默认kindnet不执行NetworkPolicy；生产/多机另验 |
| [真实本机Keycloak公开CLI](local-keycloak-acceptance.md) | 官方26.8.2软件，30通过/0失败/0未运行/1不适用，模型及任务均0 | 私有测试CA的HTTPS前端、明确loopback HTTP开发合同；组织IdP/生产TLS/GUI浏览器另验 |
| 最终source6一小时 | 3600.002秒，720/720完成一次，0失败，p95 59.990ms | 六进程资源增长均在预设范围；单机低速离线负载，不是饱和容量/生产SLO |

初次实际Qwen四框架各7/8、总28/32及82次请求保持原样；本轮新增验收没有再调用
云模型，也不从合成小样本推导总体领先。完整范围见[模型回执](acceptance/rust-four-area-live-20261129.json)。

## 冻结源码与后续文档

本地候选v6的Rust运行时、源码包与安装绑定：

```text
commit  1f7f3851373544d6395121a1b46600957d36fece
tree    96a2da6e5b61e27b2c7790fa53342f49e249b71a
manifest SHA256
7e5d33d671ce7992d43bc9aa6f14742f7ee6cfa9e8408022fa47bc57b99336a3
source.tar.gz SHA256
66e0561412aef9f9723defd85fb2af4a383bd47eb4a084857451489adf2e5931
```

656个文件、5,498,605字节，私有候选仓库与bundle在
`D:/taskloom-four-area-20261129/candidate-source-v6`和`source-bundle-v6`。
这是本地未签名候选，没有GitHub推送、注册表发布或维护者签名声明。
源E工程HEAD与staging保持原状。仅派生树中的skills/registry.py按既有属性规则归一LF；
评分profile的18份raw输入与profile本身不发生Git行尾转换。

本跟进文档、之后的总回执、更新后的README/路线图，以及新增组件验收CLI/文档
是冻结后的侧车。运行时仍按v6源码和binary SHA验收；每个新脚本有自己的源码
SHA与实际执行回执，不把它们假装包含在旧manifest中。下一次公开源码发行必须
重新冻结实际发布树，不能复制旧候选hash。

## 后续验收的真实边界

一小时稳定性使用单独冻结合同与source/binary身份；v5基线完成720任务一次，
RSS/handles均在预设范围。v6使用独立数据库实际完成3600.002秒、720/720任务一次，
0失败，p50 32.565ms、p95 59.990ms、max171.835ms。六进程RSS峰值增长
9,146,368–21,000,192字节，handles峰值增长14–163，均在运行前冻结的门槛内。
每项目每10秒一任务，单机离线工作负载不能证明饱和吞吐或长期生产SLO。
root自有PG在所有使用者结束后核对完整ID/label并停止，容器/数据库/私有证据保留；
Keycloak、kind及MSRV构建容器按各自回执清理，没有删除共享缓存或修改全局配置。

真实Keycloak软件互操作与本机kind是独立组件验收；开发loopback、私有测试CA、
单机节点及HTTP测试开关必须按实际配置列明，不能当成用户组织IdP/云TLS/多机认证。
Kubernetes镜像/工具来源与digest、实际Pods/SQL、401/403/409和撤销等结果分别封存；
原始Secret、kubeconfig、token、SQL和私有archive不发布。

Keycloak实际公开CLI的源码与运行前后SHA一致，独立public投影扫描未发现已知私有
值、JWT或私钥。历史v1/v2/v3的证书、CookieJar及logout期望失败分别保留；v4与
公开v5均30通过，不能倒填旧运行分母。公开侧车不重建运行时，显式要求调用者提供
binary/Python/Docker和镜像pin；各环境需先审阅对应来源及构建见证。

Linux1.86先前官方工具链下载超时、Windows bind cache慢的尝试各自保留未完成结果。
后续使用已缓存的Daocloud `library/rust`内容、明确DockerDesktop endpoint与独立
Linux volumes，source6只读、network none、pull never、私有cache及全新target，
完成真实1.86核心库64项与完整check。没有独立核对DockerHub跨注册中心digest，
不能把缓存镜像的来源标签称为维护者签名或上游发行证明。容器已清理，自有两个
带label的volume保留供复核；没有挂载WSL构建image。

历史两次600/700ms失败仍未归因。已找回原日志、记录证据缺口并区分18项受控
调度/SQL锁机制；新增心跳首次spawn延迟及原断言失败时安全诊断。新通过或日志
区间重叠都不能追认历史原因，详见[历史追查回执](acceptance/lease-history-followup-20261129-v1.json)。

## 后续源码包的边界

源码6冻结后新增的公开Keycloak/kind验收入口、文档与回执应一并进入下一份完整
源码包。运行时、原有Rust测试和Cargo锁保持原字节；源码6的测试不改标新commit。
安装器另修复了环境清理后未限制构建并发的问题，明确固定2个jobs；原有标准库
admission10项已通过，实际新包重建和business案例仍以新包自己的回执核对。
归档及其manifest不包含引用自身hash的后续验收回执；这类包外证明单独绑定源码、
工具和产物。未提供维护者私钥/公钥身份时，只能生成未签名本地候选，不发布。
