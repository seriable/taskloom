# PostgreSQL / pgvector：显式完整代际发布

这是四项改进批次的 SDK 合同，使用现有 `database` feature 和 sqlx，不引入云 SDK
或 pgvector Rust crate。向量通过参数化的文本参数转为 `public.vector`。本地完整
`CorpusSnapshot`、原文和 `EmbeddingIndex` 保留为证据及身份基准；远端只返回
`chunk_id` / cosine score，不能替换原文、指定工具或改变 scope。

## 来源与配置

```json
{
  "url_env":"REVIEWED_PGVECTOR_URL",
  "namespace":"reviewed-tenant/project",
  "index_name":"knowledge",
  "timeout_ms":10000,
  "max_connections":4,
  "max_points":10000,
  "max_dimensions":4096
}
```

`PgvectorConfig::validate()` 和 `binding()` 不读取凭据或联网。`PgvectorClient::connect`
只解析所选环境变量并连接 PostgreSQL，不创建表或安装扩展；错误不回显 DSN、数据库
错误原文或参数。`with_pool` 接受宿主已配置的 PgPool，连接安全和日志策略由宿主管理。
配置中的 namespace/index 和连接变量名及资源限额进入目标 binding。数据源不是
Agent query 可选择的字段，App 宿主须将 namespace 与已认证 tenant/project 绑定。

所有数据和管理见证表名固定且限定 `public` schema，namespace/index/模型/向量/ID 全部参数绑定。
向量类型和 cosine operator 也显式限定 public，避免由 search_path 选择其他实现。
宿主必须限制数据库角色的权限，SDK 的 scope 绑定不代替数据库 ACL/RLS。

## 显式 bootstrap

部署者先在专门审阅的数据库中安装 pgvector；SDK **不执行 CREATE EXTENSION**。
只有宿主显式调用 `client.bootstrap()` 才创建以下表：

- `public.taskloom_pgvector_generations`：不可变完整代的 corpus/index/model 元数据。
- `public.taskloom_pgvector_points`：代绑定的 chunk ID 和 vector，不存原文。
- `public.taskloom_pgvector_active`：scope 的 active pointer 与单调 revision。
- `public.taskloom_pgvector_ann_indexes`：显式 ANN 管理的精确计划、单调 revision、
  OID/definition、present 状态和已提交操作 binding；删除后保留见证。

bootstrap 用事务和固定 advisory lock 串行化并发建表；已有不兼容 schema 不会自动
ALTER/migrate。它要求 vector 扩展已经安装在 public，否则拒绝且不留部分建表。
首次生产部署应由部署者审阅表结构、权限、容量与备份策略。

## 发布、删除、清空和恢复

```rust,no_run
use taskloom::runtime::rag::{PgvectorClient, CorpusSnapshot, EmbeddingIndex};
# async fn publish(client: &PgvectorClient, snapshot: &CorpusSnapshot,
#                  index: &EmbeddingIndex, model_identity: &str)
#                  -> Result<(), taskloom::runtime::RuntimeError> {
let previous = client.active().await?;
let planned = client.generation_binding(snapshot, Some(index), model_identity)?;
let receipt = client.publish(snapshot, Some(index), model_identity, previous.as_ref()).await?;
# let _ = (planned, receipt);
# Ok(()) }
```

发布前校验完整本地 snapshot/index/model；默认 exact 最多 10000 points、4096 dimensions，
并受原 EmbeddingIndex 的总 value 上限限制。`expected=None` 只允许首次发布。
后续必须提供实际的 `PgvectorActive`，包含 revision 和 generation/corpus/index/model
完整绑定。它不只是一个可发生 A→B→A 的 hash；revision 防止旧 receipt 再被采用。

一个事务锁住当前 active row，写入完整 generation 和所有 points，更新 active
pointer，然后清除同 namespace/index 的旧代。CAS 竞争只有一个胜者；事务取消、
语句超时或失败不会发布半代。此事务只覆盖这个 pgvector 数据库，**不宣称与本地
corpus、embedding 费用账本或 App 状态组成分布式事务**。

删除文档后，宿主先生成精确的新本地 snapshot/index，再明确发布完整新代；旧代
points 随事务清除。清空使用经验证的空 snapshot、`index=None`、明确模型身份与
当前 active，发布空 tombstone，保留并推进 revision。不得删除 active pointer 后
重置版本来规避旧读者隔离。SDK 不触发隐式 embedding 或自动 source sync。

commit ACK 丢失或超时后，**不自动重发 publish**。宿主事前保存 planned binding，
用 `active()` 检查，再明确调用
`reconcile(snapshot, index, model_identity, planned_binding)`。只有当前数据库代与
完整本地计划完全一致才返回 receipt；reconcile 不写入、不调用 embedding、不选用
其他模型。数据库完全不可达或 active 已被其他代替换时保持未知/冲突，不能伪造成功。

## 检索与费用

`PgvectorRetriever::new(client, receipt, model, snapshot, index, min_score)` 冻结发布
receipt 和宿主 EmbeddingModel。每次检索先检查本地绑定及远端 active；旧 pointer
在付费 query embedding 之前拒绝。空代直接返回空结果，不调用 embedding。

实际 embedding 完成后还会在 SQL 事务内再次核对 active；持有共享 row lock 执行
同代 query，避免索引发布把一次查询拆成不同版本。若 embedding 期间 active 改变，
此次查询拒绝，但已有 embedding 用量仍按宿主账本保留。

查询有 top_k 1..20、有限且非零 query vector、精确维度和 cosine threshold 校验。
远端返回未知/重复 ID 或非有限/越界 score 会拒绝。`rag::search` 再从原本地 snapshot
取原文/来源/定位，远端没有“替换正文”的入口。远端错误排序、损坏或恶意数据库仍可能
影响召回；这些检查不代表对远端向量完整性的密码学认证。

数据库容量/连接与查询费用不属于模型生成 RunBudget；query embedding 由传入的
EmbeddingModel 计量。发布本地已生成向量不再次 embedding，但 PostgreSQL 资源和
基础设施仍有独立成本。本版使用有界精确 cosine 查询，不创建 HNSW/IVFFlat 索引，
不承诺大规模向量性能或生产多区域 HA。

## 本地真实验收

`tests/agent_pgvector.rs` 默认只运行纯配置/本地验证；真实数据库测试明确 ignored，
只有显式 owned `TASKLOOM_TEST_PGVECTOR_URL` 才手动运行。2026-11-29 本轮已在独立
loopback PostgreSQL 16 + pgvector 容器实际运行全部控制，包括：

- 完整发布、同 revision 竞争、scope/index 参数化及 source/model 绑定。
- 本地原文取证、远端 foreign ID 拒绝，stale pointer 在 query embedding 前拒绝。
- 删除/清空、旧向量清理、空代零 embedding、A→B→A 旧 receipt 拒绝。
- 重连后按准确计划 reconciliation；应用丢弃 receipt 不冒称 TCP COMMIT ACK 故障注入。
- points 表锁让新代写入超时，旧 active/原 vectors 保持，未留下 staged generation。
- 独立无扩展数据库证明 connect 无 DDL、bootstrap 不自动安装 extension。

上述早期SDK控制没有注入TCP确认丢失；后续App真实wire控制单列如下。
真实云 PostgreSQL、TLS/角色策略和长期负载仍需对应环境验收。
不能将本地容器和协议向量夹具称为学习模型效果或生产认证。

```console
cargo test --features database --test agent_pgvector
# 仅对明确 owned fixture 设置私有 URL 后：
cargo test --features database --test agent_pgvector -- --include-ignored
```

## App 与 CLI 发布合同

`AppRetrieval.pgvector` 接受上述目标配置。App 把配置 namespace 与实际存储 dataset/
tenant/project 或文件源 root 身份再做绑定；复制索引/发布文件到另一 source root
不能继承原发布权限。pgvector 与 Qdrant 互斥，当前也拒绝 live_index、query_prefix
及 semantic_min_lexical_terms，避免静默忽略这些控制。

CLI 提供显式 `pgvector-bootstrap`、`pgvector-status`、`index-publish-pgvector PLAN`
和 `index-reconcile-pgvector PLAN`。普通 `index-status` 保持冷读，不连远端数据库。
PLAN 是宿主审阅的 `PgvectorPublicationPlan` JSON：

```json
{
  "expected_revision":1,
  "retrieval_binding":"来自本地 index-status 的 configuration_binding",
  "index_binding":"来自本地 index-status；空代为 null",
  "expected_active":null
}
```

后续 `expected_active` 必须完整复制实际 `pgvector-status.active`，包含单调 revision
和所有 source/model 绑定。完整当前本地索引与 corpus 才可发布；pending 增量索引不能
被当作可发布结果。App 在文件/SQL 中先持久化 publication intent，再调用远端发布。
远端成功但本地最终保存失败，仍按 pending/unknown 处理，禁止自动重复；只有原 PLAN、
原 generation 和原预期 revision 同时吻合的显式 reconcile 才可采用远端结果。

SDK 明确 CAS Conflict 表示事务在提交前被拒绝，App 记录 `rejected_before_commit`
及 `rejected_plans` 的计划/代 hash、预期 revision；允许用户审阅新的显式 PLAN。
它不会把通用 Storage、超时或连接中断当作已知拒绝。已知拒绝历史有 64 项上限，
满后要求明确归档/迁移，不截断审计。配置、状态和 CLI 均不把安装/建表视为 Agent
获得额外数据或写权限。

`tests/app_pgvector.rs` 已在同一 owned fixture 真正执行 HTTP 取证、发布/空代、
源 root 隔离、已知 CAS 拒绝、新计划、旧 reader 零额外 embedding，以及 SQL 已提交而
最终本地 checkpoint 失败后保留原 intent、拒重复/变计划、精确恢复和 revision/ABA。
同文件还在 ADC refresh 暂停期间 fence 唯一 SQL build lease，确认刷新后模型发送前
再次验证 ownership：模型 HTTP 为 0，已持久化 reservation 保留。这是受控本地故障
证据，不能推广为远程网络或任意租约时序的全部证明。

```console
cargo test --features app,database,native-credentials --test app_pgvector -- --include-ignored --test-threads=1
```

## 后续真实 TCP 提交边界控制

`tests/support/pg_commit_proxy.rs`在明确授权的loopback PostgreSQL连接上解析有界协议，
实际控制两个不同边界：阻止COMMIT到达后端并断连；后端完成COMMIT后扣住确认再断连。
独立直连SQL见证分别确认远端没有active/vector与已存在完整active/vector，避免仅凭
客户端报错推断提交状态。两项控制均实际通过，embedding各一次、费用记录不变；
重复publish及变更计划仍拒绝。只有已提交情形的原精确计划reconcile成功，未提交
情形保持pending，不能靠“重连成功”自动重新发布。

```console
# URL须指向调用者授权的可丢弃loopback PG16+pgvector库，私有环境中设置。
# TASKLOOM_TEST_PGVECTOR_WIRE_RECEIPTS须设为新的私有绝对输出目录；两项测试分别新建不同回执文件，拒绝覆盖。
cargo test --locked --features app,database --test app_pgvector app_pgvector_tcp_commit_ack_loss_keeps_pending_and_exact_reconcile -- --exact --ignored --nocapture --test-threads=1
cargo test --locked --features app,database --test app_pgvector app_pgvector_tcp_precommit_disconnect_keeps_pending_without_publication -- --exact --ignored --nocapture --test-threads=1
```

本控制要求本机明文协议测试连接，不修改生产TLS策略；原数据库与文件证据私有保留。
源码、实际测试binary及两情形wire计数的SHA由[后续验收](four-area-followup.md)关联，
云PG/TLS故障、多机分区及生产容量仍未由这两项控制证明。


## 显式 HNSW / IVFFlat 近似检索

默认仍为精确 cosine 排序。省略 `ann` 或设置 `ann:null` 后，序列化会省略该字段，
旧 JSON 字节结构和 `pgvector-target-v1` 指纹保持一致。精确查询使用不能匹配 ANN
排序索引的距离表达式，避免数据库中存在 ANN 索引时默认合同静默变为近似检索。

需要近似查询时，在 `PgvectorConfig`（App 中为 `retrieval.pgvector`）显式增加以下
二选一配置。当前只接受 `metric:"cosine"`，不把其他距离的数值冒充既有 cosine 分数：

```json
{"ann":{"method":"hnsw","metric":"cosine","m":16,"ef_construction":64,"ef_search":40}}
```

```json
{"ann":{"method":"ivfflat","metric":"cosine","lists":100,"probes":10}}
```

HNSW 限制为 `m=2..100`、`ef_construction=4..1000` 且至少为 `2*m`、
`ef_search=1..1000`。IVFFlat 限制为 `lists=1..32768`、`probes=1..lists`。
实际向量维度必须为1..2000。ANN 显式配置允许 `max_points` 上限放宽到100,000，
但仍同时受本地 `CorpusSnapshot` 当前10,000 documents/100,000 chunks、EmbeddingIndex
4,000,000总values和现有文件资源上限约束；配置上限不是已验容量。例如768维实际
仍受约5208 points的value约束，不能仅凭100k配置宣称100k高维容量。默认 exact 的
10,000 points上限不变。

SDK 必须显式调用 `EmbeddingIndex::build_for_ann(snapshot, model, document_context,
max_points)`，采用新格式v3（正文）/v4（标题+正文），最多100k chunks、2000维。
原 `build`/`build_with_document_context` 仍生成v1/v2，10k和4M values门槛不变，
序列化不增加字段。App只有明确配置ANN时才选择新builder；增量复用保留原格式，
旧v1/v2超过10k须显式完整重建，不会隐式升级旧索引。旧二进制会拒读v3/v4，应保存
原索引、原corpus、原配置/费用账本用于明确回滚，不能只把version改回旧数字。
移除ANN配置也不会自动采用v3/v4。

全部 ANN 参数，包括 ef_search/probes，进入 target、generation 和 retriever 身份，
App 的 retrieval_binding 也随之变化。改方法、参数、模型、维度或 target 不会继承
旧代的发布、审批或恢复权限。同 namespace/index 已存在不同 target 时仍拒绝采用；
应明确选择新 namespace/index 和相应新本地索引/发布配置，不得改写旧发布日志。

### 显式创建与真实检索路径

扩展安装、四张表的 bootstrap、完整代发布、ANN 索引创建都是独立的显式宿主操作。
创建 ANN 之前，必须已有精确确认的完整 active 代。`PgvectorClient::ann_plan` 从
当前 target、完整 active（含revision/corpus/index/model/dimensions）和 ANN policy
生成计划；物理索引名仅含固定前缀与48个十六进制字符，长度小于 PostgreSQL 的
63字节标识符上限。显式CREATE事务固定 `max_parallel_maintenance_workers=0`，
避免隐式并行维护占用容器共享内存；不修改数据库/daemon全局配置。此选择源于已保留的
默认64MiB Docker shm真实创建失败，不是扩大共享内存或隐藏重试。
部分索引谓词只插入已验证的64位十六进制 generation binding，
不把 namespace、模型、DSN或任意用户 SQL 插入 DDL。维度和索引参数均先做整数范围
检查；其他查询值继续参数绑定。

创建使用带维度的 `embedding::public.vector(dimensions)` 表达式及显式
`public.vector_cosine_ops`。SDK/App 的实际 ANN 查询使用同一表达式、同一代谓词，
事务内通过参数化 `set_config` 设置 `hnsw.ef_search` 或 `ivfflat.probes`，并对这次
查询关闭 seqscan 作为规划偏好。它不是仅建 DDL 后继续走旧精确排序。数据库优化器
仍负责具体执行计划；本地测试另外检查真实 EXPLAIN 选择相应 ANN 索引。

```rust,no_run
use taskloom::runtime::rag::{PgvectorClient, PgvectorAnnChange, PgvectorAnnOperation};
# async fn create(client: &PgvectorClient) -> Result<(), taskloom::runtime::RuntimeError> {
let active = client.active().await?.expect("explicitly published nonempty generation");
let index = client.ann_plan(&active)?;
let expected = client.inspect_ann(&index).await?;
let change = PgvectorAnnChange {
    request_id: "reviewed-create-001".into(),
    operation: PgvectorAnnOperation::Create,
    index,
    expected,
};
// SDK host: persist this exact change before remote mutation.
let observed = client.change_ann(&change).await?;
# let _ = observed;
# Ok(()) }
```

现有 `PgvectorRetriever` 和 App hybrid 读取器根据显式 policy 使用 ANN；没有单独的
弱权限工具入口。远端仍只提供 ID/分数，本地原文仍是权威证据。未创建/已删除/同名
替换的索引会在模型 embedding 之前拒绝；active 或本地代过期也继续在 embedding
前拒绝，查询事务内再次检查。空代不需要索引，也不触发 embedding。读查询不会
CREATE、DROP、自动补建索引、训练IVFFlat、重新发布或同步来源。

近似检索可能漏掉真实近邻、返回少于 top_k 的结果，边界分数和相同距离候选也可能
随索引及参数变化。IVFFlat 的 lists/probes 需要按实际数据量选择，少量测试数据用
lists1不代表生产建议。这里不承诺精确召回、特定召回率或生产性能。

### 管理 CAS、OID 与未知结果

`PgvectorAnnChange` 必须携带受限的 `request_id`、`operation`（`create`/`drop`）、
原 `index` 计划和完整的 `expected` inspection。管理事务使用专门 advisory lock，
核对精确 revision、target、计划、物理 OID、catalog definition、访问方法和有效性。
同名但新OID的替换索引不能被采用或删除。CREATE/DROP 和 operation binding 见证
在一个 PostgreSQL 事务内提交。DROP 保留原OID/definition和递增revision的墓碑；
旧代 points 被新发布删除时，ANN 索引也不会隐式执行 DDL 删除，须按原计划显式退役。

SDK 调用方须事前持久化意图。App 的 `manage_pgvector_ann` 已在远程修改前保存精确
intent；文件模式使用操作系统锁，SQL模式使用对应 dataset/namespace 的受保护
SQL对象和 owner lease，不会回落到本地文件。它复用 index guard，并在派发及记录
完成前核验 SQL owner fencing。跨远端 DDL 与本地状态仍不构成分布式事务；最终本地
记录失败时保留 pending/unknown，不自动重复。

超时或丢失 commit ACK 后，使用 `inspect_ann` 查看，再以**原始 change** 调用
`reconcile_ann_change`（App 为 `reconcile_pgvector_ann`）。只有远端保存的精确
operation binding、预期递增revision及目标物理状态一致，才能确认原操作已提交。
当前不存在索引但没有该操作见证，不能证明“从未派发”或“可以重试”：继续保留
pending，拒绝换request_id或再次调用 CREATE/DROP。即使共享host挡住重复操作，也
不能当作远端成功。明确的 CAS Conflict 是提交前拒绝，需重新检查后另行审阅计划。相同的已确认App
管理intent可在本地幂等复用历史回执，不再次执行DDL；这不声明索引当前仍存在，
当前状态须另行inspection，读查询仍复核物理索引。
错误仍不回显 DSN、SQL参数或数据库原始报错。

### App / CLI 管理

普通 `index-status` 保持冷读。下列命令是宿主显式联网管理，不加载模型/MCP凭据，
不调用 embedding：

```powershell
taskloom --config host.json pgvector-ann-status
taskloom --config host.json pgvector-ann-inspect ann-index-plan.json
taskloom --config host.json pgvector-ann-manage ann-create.json
taskloom --config host.json pgvector-ann-reconcile ann-create.json
```

`pgvector-ann-status` 的 `inspection.index` 是精确索引计划，完整 `inspection`
是 change 的 `expected`。例如，宿主先检查输出，再创建新文件，保留原文件用于未知
结果恢复：

```python
import json, subprocess, uuid
from pathlib import Path
status = json.loads(subprocess.check_output([
    "taskloom", "--config", "host.json", "pgvector-ann-status"
]))
observed = status["inspection"]
change = {"request_id": uuid.uuid4().hex, "operation": "create",
          "index": observed["index"], "expected": observed}
with Path("ann-create.json").open("x", encoding="utf-8") as file:
    json.dump(change, file, ensure_ascii=False, indent=2)
```

删除同样使用新检查的完整 inspection，`operation` 改为 `drop`，保存到另一个新
change文件。检查较旧代时，显式传入保存的 `ann-index-plan.json`，不能误用当前代
status。pending时只能核对原change，不得用新生成的文件替代。SQL模式下的管理
记录跟随SQL dataset，不依赖该命令所在机器的本地state目录。

### 本地验证范围

```powershell
# 先在私有环境设置 TASKLOOM_TEST_PGVECTOR_URL；另设置新的私有绝对
# TASKLOOM_TEST_PGVECTOR_WIRE_RECEIPTS 输出目录，既有TCP控制拒绝覆盖回执。
cargo test --locked --features app,database --test agent_pgvector --test app_pgvector -- --include-ignored --test-threads=1
```

真实数据库测试需要调用者明确授权的可丢弃 PostgreSQL16/public pgvector 库，通过
私有环境变量 `TASKLOOM_TEST_PGVECTOR_URL` 指定。fixture embedding 为确定性的
loopback协议数据，不能当作模型质量、召回率或大规模吞吐实测。测试覆盖默认旧JSON/
目标黄金指纹、非法参数/metric、两种真实索引和查询计划、SDK/App HTTP检索、本地原文、
SQL管理记录无文件回落、OID替换拒删、陈旧代在embedding前拒绝，以及真实TCP层
CREATE/DROP丢ACK和提交前断连；提交前无索引仍保留pending。测试结果和实际source/
binary绑定另行记录，不以旧exact回执自动认证新增ANN。


容量控制的固定输入见 `tests/support/ann_uniform_fixture.rs`：12,001条等长、同源文本，
第i条向量为 `[cos(2πi/12001), sin(2πi/12001)]`，SDK与App共用同一生成器和文本。
这是二维协议容量控制；新输入不证明真实embedding或高维业务容量。
先前冻结r2使用1个alpha正向量与12,000个完全相同的正交beta向量，实际HNSW选对
索引和scope，却漏掉唯一正相似近邻；该失败及exact reference/ANN计划独立保留，
没有调ef、隐藏精确fallback或将旧失败改写为新输入通过。ANN近似召回边界仍存在。


Rust调用方直接构造 `PgvectorConfig` 字面量时需补 `ann:None` 或显式策略；已有JSON
无需添加字段。新ANN策略/新本地索引格式应作为明确的新运行配置，不自动迁移旧运行。


本次实际验收见 [ANN 本地回执](acceptance/pgvector-ann-20261129-v1.json)：冻结新源码
r5顺序执行52/52通过（hybrid15、SDK pgvector7、App pgvector11、App retrieval19），
failed/ignored/not_run均0，295.98秒。SDK两种索引各实际发布/索引/检索12,001点；
App对同一固定原文完成376个明确标记的loopback embedding批次、0新增embedding的
增量复用、完整SQL发布、HNSW创建和1次HTTP查询。App设置词法权重0并要求semantic
命中，返回文本逐项与本地原文核对；不借词法命中掩盖ANN空结果。独立只读SQL也按
同源corpus binding确认实际points表恰12,001条、2维；测试后显式DROP留下管理墓碑。

这些是二维协议/容量与恢复控制。100k只是配置上限，未实测100k或真实高维吞吐。
相同运行中的实际CLI来自root明确的全feature编译，调用前后字节hash一致，另行绑定；
不以共享target里较早cargo-artifact的feature声明冒充实际调用的CLI身份。单独的r4
不可变App EXE容量通过结果也单独保留，不追认为r4原整批成功。

原r2稀疏分布失败，以及r3默认Docker共享内存不足、一次测试输入误替换、r4恶意OID
替换fixture漏设本地维护资源限制，全部保留原failed/not_run及52行分母。修复测试接线
和资源设置后才使用新out重验；原alpha回归输入及OID拒删断言保留，ANN参数未为新
输入调优，没有扩大daemon共享内存或隐藏精确fallback。最终通过不改写这些历史。
