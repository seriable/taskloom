**简体中文** | [English](sql-storage.en.md)

<a id="sql-runtime-stores"></a>

# SQL 运行时存储

可选的 `database` 功能提供 `RunStore`、`WorkflowStore`、`SessionStore`、`CorpusStore` 和 `MemoryStore` 的 SQLite 与 PostgreSQL 实现。默认功能集仍为空，支持的 Rust 版本仍为 1.86。后续的 [SQL Application 集成（英文）](sql-application.md)会显式为 API/CLI/UI、skills 和 embedding 状态选择这些存储。[SQL 身份（英文）](multi-user-service.md)保护独立的项目范围服务。[生成配额（英文）](generation-quota.md)现在通过事务实现项目准入。显式的[持久化队列与 worker（英文）](durable-queue.md)补充了带栅栏的跨进程执行/控制、迁移和有界负载证据。P0 质量门禁与这些持久化/服务控制仍是独立事项。

<a id="explicit-setup"></a>

## 显式设置

```toml
taskloom = { version = "0.2.0-alpha.1", features = ["database"] }
```

```rust,no_run
use taskloom::runtime::database::{DatabaseNamespace, DatabaseOptions, SqlDatabase};
# async fn example() -> Result<(), taskloom::runtime::RuntimeError> {
let db = SqlDatabase::sqlite("runtime.sqlite", DatabaseOptions::default()).await?;
db.migrate().await?; // explicit transaction; no migration during a model call
let scope = DatabaseNamespace::new("tenant-a", "project-a")?;
let runs = db.runs(scope.clone());
let workflows = db.workflows(scope.clone());
let sessions = db.sessions(scope);
// Pass these stores to the existing durable agent/workflow/session APIs.
// Stop and await active invocations, then drop their leases before closing:
db.close().await;
# Ok(()) }
```

使用 PostgreSQL 时，在本地从宿主管理的凭证环境中读取 URL，再调用 `SqlDatabase::connect(&url, options)`。不要记录 URL，也不要把它放入模型提示词。原生示例使用 `TASKLOOM_DATABASE_URL`；测试使用 `TASKLOOM_TEST_POSTGRES_URL`。`DatabaseNamespace` 必须由可信宿主在授权后选择。调用者自行提供 namespace 并不等于身份认证。示例中的 tenant/project 参数仅属于可信本地操作员输入。

`SqlDatabase::sqlite(path, options)` 会冻结绝对路径，并转义 Windows 盘符、空格和 Unicode。`sqlite_url(path)` 为其他 SQL 客户端返回同一显式文件 URL。通用 SQLite URL 必须指向文件；内存模式和自定义 VFS 会被拒绝。不要将数据库文件及 WAL/SHM 文件放入源码仓库。

<a id="transactions-ownership-and-limits"></a>

## 事务、所有权与限制

schema version 3 包含 `taskloom_meta`、`taskloom_records`、`taskloom_leases`、`taskloom_jobs` 和 `taskloom_job_bindings`。带版本的 JSON TEXT 封装绑定 namespace、记录 family 和对象 ID。检查点和预算 generation 单调递增；相同 revision 必须对应完全相同的内容。trace 父级绑定不可修改。会话更新采用仅追加的 compare-and-swap。大整数和小数值保留运行时现有的 JSON 语义。

V1/v2→v3 迁移必须显式执行，要求停止旧宿主且没有活跃 lease。版本屏障阻止不参与 quota/queue 准入的旧二进制继续操作；dataset identity 以及 version-1 JSON 封装/检查点会保留。详见[配额迁移（英文）](generation-quota.md#schema-v2-migration)。现在所有 SQL 模型即使没有配置单次运行费用上限，也必须提供已知价格和最高费用。

SQLite 使用 WAL、synchronous FULL 和 immediate 写事务。PostgreSQL 使用同步提交，以及五秒的语句/锁超时。默认连接池包含四个连接（允许 2–32 个）；记录最大为 64 MiB，记录 ID 最大为 256 个 UTF-8 字节。tenant/project 标识各接受 1–64 个 ASCII 字母、数字、点、下划线和连字符。

基于数据库时钟的 lease 每隔 TTL 的三分之一续期一次（默认十秒，允许 100 ms–300 s）。过期所有者不能复活自己的 lease。后继所有者会增加 fencing epoch；旧所有者延迟到达的释放操作不能解锁后继所有者。写操作会在事务内、提交前核对仍有效的 fence。持久化模型/工具和工作流派发也会在保存意图后、调用回调前核对所有权。丢失所有权后停止新的派发。数据库 fence 无法让外部服务参与同一事务：调用后崩溃仍可能留下未知效果。原有的精确审批、派发前持久化费用预留，以及显式对账要求仍然适用；这不会增加外部效果 exactly-once 保证。

在 `close()` 之前先释放 invocation/lease。连接池最多等待五秒，排空已入队的条件释放操作；真正被杀死的进程仍依赖 lease 过期。在 invocation 仍在运行时关闭连接池不受支持。`SqlRunStore::inspect_budget` 读取原始预留 journal。较晚保存的检查点可能含有更新、已结算的 generation，因此不能把这些观察值相加，也不能将其解释为相互独立的费用。

<a id="migration-and-backup"></a>

## 迁移与备份

现有文件存储用户无需改变。启用 Cargo feature 不会改变他们的存储。`migrate()` 在事务中显式创建当前 schema v3，并支持显式的 v1/v2→v3 升级；升级前必须停止旧宿主并等待活跃 lease 释放。遇到不支持的版本会拒绝。当前的停机迁移及保留关键状态的回退操作入口见[历史 schema 迁移](HISTORICAL_SCHEMA_MIGRATION.md)。目前不支持批量文件到 SQL 导入，也不会自动降级 schema。在有单独验证过的导入器之前，应保留原有文件状态。以后改变 schema 前，应先备份。

执行可复现备份流程前，先停止 writer 并等待所有权释放。请使用 SQLite 的在线备份 API，不要在缺少 WAL 的情况下直接复制运行中的数据库文件。PostgreSQL 使用 `pg_dump -Fc`，然后通过 `pg_restore --exit-on-error --single-transaction --no-owner` 恢复到新数据库。允许新工作准入前，应先验证运行时的冷读快照。恢复库中保留的 lease 必须过期后才能接管。数据库时钟和权限仍属于运维责任。这些流程仅覆盖三个核心表，不是模型权重、上传文件、skills、外部 embedding ledger 或整个应用的备份。最初的核心验收只检查 run/workflow/session 状态。后续 `--kind knowledge` 备份探针还会核对 corpus、来源会话和 memory tombstone。

<a id="reproduction-and-acceptance"></a>

## 复现与验收

```powershell
cargo test --locked --features database --test database sqlite
python examples/database/postgres_fixture.py --help
python examples/database/postgres_fixture.py create target/my-owned-postgres
# Load TASKLOOM_TEST_POSTGRES_URL privately from the fixture credentials file.
cargo test --locked --features database --test database postgres -- --ignored
cargo build --locked --features database,openai --example database_native
python examples/database/accept_native.py target/my-native-sql --config target/native-generation-4b-config.json --example target/debug/examples/database_native.exe --postgres-fixture target/my-owned-postgres --model-log target/my-model.log
python examples/database/backup_acceptance.py target/my-backup-check --native target/my-native-sql --postgres-fixture target/my-owned-postgres --example target/debug/examples/database_native.exe
python examples/database/postgres_fixture.py remove target/my-owned-postgres
```

fixture 辅助工具会在删除前验证归属，且绝不打印密码。它使用源码中声明的、已缓存的官方镜像精确 digest；镜像缺失或不匹配时拒绝运行，不会拉取镜像。不要公开私有的 `credentials.json`、数据库文件或 dump。原生生成要求一个已经运行、明确标价为零的回环 API，以及为其配置的密钥环境和价格；验收 harness 会拒绝付费端点。单独保留的模型清单和启动方式见 `native-evaluation.md`。

`acceptance/p2-sql-stores-20261128.json` 保留实际 SQLite 和官方 PostgreSQL 16.15 测试、原生双角色工作流/双 turn 会话、独立冷读进程、scope 隔离、带持久化支出的真实进程死亡、TTL 接管、未知用量，以及备份/恢复快照。每个后端通过了 11 项生命周期控制。每次中断的请求都会保留未知的响应用量；恢复阶段刻意将生成截断为 128 tokens，并以 `model_error` 停止。这是存储/恢复证据，不是长任务质量成功的结果。所有原生 API 价格/上限都明确为零；不计硬件、电费或当前聊天费用，也不据此推断 embedding/工具费用或框架排名。

早期的 Windows URL 处理和立即重新进入执行时的关闭失败仍保留记录。第一轮原生验收通过了核心操作，但因异步释放/连接池关闭竞争而在终态重新进入时失败。最终一轮在修复释放排空后重跑了两个后端。在该历史批次中，广泛的并发服务/负载验收、经过身份认证的隔离和应用集成，在 `p0-p2-roadmap.md` 中仍未完成。

<a id="sql-corpus-and-memory-follow-up"></a>

## SQL 语料与记忆的后续扩展

`db.corpus(namespace)` 和 `db.memory(namespace)` 使用自 schema 1 沿用的记录表结构（当前数据库 schema 为 3），通过增加记录 family 扩展能力，不改变 DDL。corpus 采用有界的完整快照更新、经验证的文档/chunk，以及可选的 expected-revision CAS。它适用于小型集合，不是数据库向量搜索引擎。现有的 `ingest`、retriever 和 `RagTool` 可通过 `CorpusStore` 使用它。SQL 修改会在事务中锁定聚合行，包括首次创建；并发 CAS writer 不能静默覆盖彼此的更新。

将 SQL memory store 和可信的 `MemoryAccess` 传给 `MemoryManager`。每个 memory scope 都必须匹配存储的 tenant/project namespace；owner 仍独立作为 key 的组成部分，并绑定在封装中。manager 保留精确来源、候选审查、显式冲突替换、编辑溯源、召回、擦除 tombstone 和不增加权限的规则。SQL CAS 保留不可修改的审计前缀，以及单调增长的已遗忘来源集合。配置的记录上限内仍预留擦除容量。擦除会移除当前有效记录的值；旧备份/验收转录和数据库物理页并不属于密码学擦除目标，不应将其描述为安全删除所有历史副本。

```powershell
cargo test --locked --features database --test database_knowledge sqlite
# Set TASKLOOM_TEST_POSTGRES_URL privately to the owned fixture first.
cargo test --locked --features database --test database_knowledge postgres -- --ignored
cargo build --locked --features database,openai --example database_native
python examples/database/accept_knowledge.py target/my-native-knowledge --config target/native-generation-4b-config.json --example target/debug/examples/database_native.exe --postgres-fixture target/my-owned-postgres --model-log target/my-model.log
python examples/database/backup_acceptance.py target/my-knowledge-backup --kind knowledge --native target/my-native-knowledge --postgres-fixture target/my-owned-postgres --example target/debug/examples/database_native.exe
```

使用 fixture 模型的数据库测试覆盖真实并发事务、冷连接、损坏/移植的封装、revision 不匹配、owner/project 隔离、标题召回、原子拒绝无效/超大输入、提取费用、审查/编辑/召回/擦除，以及会话历史不变。另行保留的原生 API 验收使用真实 Qwen3-4B 生成一个简短来源 turn 和偏好提取，随后进行明确标注的本地操作员审查/编辑/擦除。每个数据库通过十项控制，另有三项整体备份/恢复控制。原始模型输出始终与人工编辑后的值区分。这个可见的小型示例不代表广泛提取质量、语义检索或经过身份认证的多用户隔离已验收。详见 `acceptance/p2-sql-knowledge-20261128.json`。在该历史批次中，所有 P2.2 检查项仍未完成。后续 `sql-application.md` 验收了有界的持久化集成，`generation-quota.md` 验收了有界的项目生成准入，`durable-queue.md` 则补充了独立验证的 queue/worker、跨进程控制、迁移/备份和有限本地负载行为。
