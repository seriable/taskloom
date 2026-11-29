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

所有表名固定且限定 `public` schema，namespace/index/模型/向量/ID 全部参数绑定。
向量类型和 cosine operator 也显式限定 public，避免由 search_path 选择其他实现。
宿主必须限制数据库角色的权限，SDK 的 scope 绑定不代替数据库 ACL/RLS。

## 显式 bootstrap

部署者先在专门审阅的数据库中安装 pgvector；SDK **不执行 CREATE EXTENSION**。
只有宿主显式调用 `client.bootstrap()` 才创建以下表：

- `public.taskloom_pgvector_generations`：不可变完整代的 corpus/index/model 元数据。
- `public.taskloom_pgvector_points`：代绑定的 chunk ID 和 vector，不存原文。
- `public.taskloom_pgvector_active`：scope 的 active pointer 与单调 revision。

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

发布前校验完整本地 snapshot/index/model；最多 10000 points、4096 dimensions，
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
