# SQL owner / lease 的按需诊断

`database` feature 提供 `SqlLeaseDiagnostics`。它帮助区分“当前数据库行是什么状态”和“本进程实际观察到了哪些续租尝试”，不授予执行权限、不取得租约、不续租、不迁移或清理未知结果。

| API | 观察范围 |
| --- | --- |
| `SqlRunStore::lease_diagnostics(id)` | 当前 tenant/project 下的 run lease；私有 store 保留原访问校验 |
| `SqlWorkflowStore::lease_diagnostics(id)` | 同 scope 下的 workflow lease |
| `SqlSessionStore::lease_diagnostics(id)` | 同 scope 下的 session lease |
| `SqlObjectStore::lease_diagnostics(id)` | 同 scope 下的对象 lease，例如 durable MCP 的宿主持久对象 |
| `SqlObjectLease::diagnostics()` | 当前持有句柄的预期 owner/epoch，与数据库实际行比较 |
| `SqlObjectLease::renewal_observation()` | 同步读取本进程续租样本；数据库不可用时也可用 |

SDK 是可信宿主接口，不认证远程调用者。宿主必须先授权 namespace/store 和被诊断对象；不要把可指定任意 tenant 的 SDK 暴露成匿名接口。

```rust
let observation = run_store.lease_diagnostics("reviewed-run-id").await?;
let json = serde_json::to_string_pretty(&observation)?;
// 由宿主显式决定本地保存/展示；没有自动日志或网络上传。
```

## 返回字段

`object_sha256` 是 namespace/family/object ID 的分域 hash；`owner_sha256` 也绑定该对象，不返回原始 owner UUID、tenant、project、object ID、数据库 URL/路径、SQL 参数或服务端错误文本。

`database` 是以下显式结果之一：

- `present`：数据库时钟 `database_unix_ms`、`expires_unix_ms`、实际 epoch、owner hash、schema version 和观察状态。
- `missing`：这次查询没看到对应 lease，仍返回当次数据库时钟和 schema version。
- `unavailable`：池、连接、查询或解码失败，返回固定类别，不拿本机时间或零值冒充数据库时钟。

`present.state` 分为 active、expired、fenced、schema_mismatch。fenced 表示本进程保留的预期 owner/epoch 与本次数据库行不同；冷进程没有预期 owner 时，不能据此猜测谁被替换。active 只表示查询时未过期，**不是派发许可、未来续租保证或健康认证**。实际执行继续使用原 ownership/fencing 检查。

`local_renewal` 包含尝试、成功、失败次数，是否仍未观察到尝试结束，最近/最大 SQL 等待耗时、timer 计划点到实际被调度的延迟，以及最近失败类别和 guard 拒绝次数。耗时来自单调时钟，以整毫秒记录，可能为 0；数据库时钟是另一条时间轴，不能简单混算。

`heartbeat_spawn_delay_ms`单独记录安排 heartbeat 任务到该任务首次实际运行的延迟。
首个 tick 计划点在 spawn 前固定为当前单调时钟 + TTL/3；如果首次 poll 延迟，
恢复时已经到期的 tick 会立即尝试原条件续租，不再额外等待一个完整 period。
这修复了已受控复现的初始调度漂移，不改变 TTL，也不会复活已经过期的 owner。
尚未运行或冷进程没有观察时该字段为 None；不会因采样持有 owner 生命期。

`recent` 最多保留 16 次续租，`evicted_samples` 明示淘汰数量。每条包括 attempt、
调度 lateness、连接池等待、SQL 执行、总耗时、固定失败类别及阶段。`dropped` 与
`interrupted_step` 表示 await 在 pool_acquire / sql_execute 阶段被丢弃；这不证明
数据库语句没有执行。`dropped_attempts` 不冒充已收到的 SQL failure。毫秒取整后
各分段为 0 是允许的，ring 不代表完整历史。

本地 registry 最多保存 4096 个弱 owner 引用及对应有界观察器；它不持有 owner
生命期。owner drop 后仍保留最近样本，以便调查调用栈已返回的错误，但此时预期
owner/epoch 与 locally_known_lost 为 None，不拿历史样本冒认当前 owner。新 owner
替换同 key 的观察器，容量压力下回收已释放条目；冷进程、另一个连接池、已被回收
或超出保留容量时，本地样本为 None，**不代表该 owner 没有心跳**。诊断本身在
等待连接/查询时不保留原 owner Arc，也不阻止最后一个 owner drop 排队释放。
局部状态与 SQL 行是分时观察，不是跨进程原子快照。

失败类别为 lease_refused、pool_closed、pool_timeout、busy_or_locked、statement_timeout_or_cancelled、transport_or_protocol、database、decode。`lease_refused` 只表示原有条件 UPDATE 未更新一行；可能是过期、owner/epoch 已变或 schema fence，单靠这个类别不能确定根因。

当前是按需 API，没有自动 tracing、OTLP 外发、metrics 标签或后台诊断任务。正常续租只多记录有界内存样本；租约 TTL、每 TTL/3 的计划、原 UPDATE 条件、失败后 lost/fail-closed、旧 owner 不复活和 release/close 规则均保留。读诊断不会触发重试、抢占或修复。

## 验收与历史失败

确定测试位于 `src/runtime/database/diagnostics/tests.rs`，使用独立本地数据库，停止**仅测试自建 owner** 的 timer 后，驱动生产同一续租函数；显式注入 expiry=0、owner/epoch 替换、schema 更改、pool closed 和持写锁。busy_timeout=0 只设置在一次性故障连接，生产设置与旧测试 TTL 不变。17ms lateness 是字段连线的受控输入，不是一次真实宿主卡顿的测量。

另外检查 hash-only 输出、读不刷新 expiry、冷池不伪造本地样本，以及连接池耗尽时诊断 future 不保留最后一个 owner Arc。原 SQLite database 和 durable MCP 控制套件分别顺序复验一次，结果单列。

显式 ignored 的 `postgres_real_diagnostics_metadata_scope_and_cold_pool_smoke` 也在受管 loopback PostgreSQL 实跑通过：验证真实 Any 类型解码、DB 时钟/expiry/epoch、held owner hash、冷池无本地样本、missing 与 UUID namespace 隔离。只创建随机 namespace 的 lease 并释放，没有 migrate/drop/reset 或修改共享 schema。

此前全量中的两次短 TTL 失败分别来自 database 600ms 和 MCP 700ms 场景；日志没有足够的 renewal/调度时序证据，仍标为 **未归因**。新测试和独立复验通过都不能追认那些失败的根因，也没有通过扩大 TTL、自动重试或忽略 stale 来替代故障。

本地范围见 [验收回执](acceptance/sql-lease-diagnostics-20261129.json)。本轮未认证真实 PostgreSQL 的每类诊断错误、跨地域时钟、长期 SLO 或所有操作系统的调度边界。

后续已按原字节找到并封存两份失败日志。600ms那次原断言只保留`matches!`为假，
未打印acquire实际返回值，不能确定是竞争取得租约还是另一类错误；700ms那次
错误合并了SQL/过期/epoch路径。原ELF也已被后续构建覆盖。日志写入区间存在
重叠，但这不证明并发构建导致失败。

18项新增受控实验区分了runtime阻塞和SQL写锁；它们都能触发失权，仍不能
追认历史原因。新初始spawn延迟控制通过；原600/700ms测试成功路径保持不变，
只在再次失败时记录固定返回类别、MCP受控分支及安全诊断，避免重演证据缺失。
详见[历史追查与新增控制回执](acceptance/lease-history-followup-20261129-v1.json)。
