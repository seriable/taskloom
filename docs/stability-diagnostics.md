# 稳定性问题的本地证据

三次历史异常仍为 **unknown**：600ms database 租约、700ms durable MCP owner、
Linux completed-stream 测试的 2s deadline。旧日志缺少当时的阶段/调度/SQL 明细；
后续测试通过或新受控实验均不能补写历史根因。

本轮确认并修复了一种真实实现缺陷：首个 heartbeat tick 原先在任务首次 poll 后
才安排为 `now + TTL/3`。600/700ms 租约在首次 poll 分别延迟约 450/525ms 时，
仍额外等待 200/233ms，错过尚存的续租窗口。新代码在 spawn 前固定首 tick，
恢复调度后立即尝试原条件 UPDATE。原 TTL、Skip 策略、失权后的 fail-closed 和
过期 owner 不复活条件均保留。这不是对上述历史两次 SQL 异常的归因。

## 显式启用任务阶段观察

```rust
let diagnostics = taskloom::diagnostics::TaskDiagnostics::default();
let result = diagnostics.scope(agent.run_traced(&task)).await;
let observation = diagnostics.snapshot();
// 宿主显式决定本地保存；没有自动日志、网络或遥测上传。
```

默认不采集。每个 handle 最多保留 128 条阶段，`evicted` 明示淘汰；并发 run 应使用
独立 handle，避免混淆嵌套阶段。阶段只有固定枚举：task、lookup、send、record、
decode、cache，以及 store_mkdir、store_blocking_queue、store_lock、
store_write_sync_persist。记录单调时钟的开始/耗时、task 的有效 deadline 预算，
不包含 label、模型、输入输出、URL、路径、凭证或原始错误。

`returned` 只表示该操作返回，可能返回错误；`dropped` 表示 guard/future 在返回前
被丢弃，不能据此推断远端没有效果。一个作用域内显式启用的 20ms timer probe
记录实际观察到的最大调度 lateness，scope 结束/drop 即 abort。没有 tick 样本时
为 None，不能写成调度正常；probe 的采样本身可能影响时序，也不能区分是哪种
资源造成阻塞。

`spawn_blocking` 不继承 Tokio task-local，因此写入线程显式收到同一诊断 handle。
**record/cache await 超时并不取消已开始的 blocking 写入。** 此时外层 record 可为
dropped，内部 lock/write 仍为 in_flight；锁释放或 IO 完成后，内部记录才改为
returned。这个区别防止把 deadline 误报成“未写盘”。

2s deadline 控制测试使用独立本地文件锁及离线 FnTransport：send 已返回，record
await 超时，blocking lock 仍在等待；释放测试自建锁后，同一个后台写入完成。
该控制证明文件阶段可以消耗整体 deadline，不证明 Linux 旧失败由文件锁引起。
OpenAI 原测试保持 2s，失败才输出白名单 JSON 的 `TASKLOOM_DIAGNOSTIC` 记录。

SQL owner 观察见 [SQL 租约诊断](sql-lease-diagnostics.md)：包含 DB 时钟/expiry、
owner/object hash、epoch、初次 spawn 延迟、timer lateness，及最多 16 次连接池
等待 / SQL 执行分段，不保存 SQL 参数或服务器错误。

## 固定测试的安全采集器

`examples/diagnostics/capture_test.py` 接收已编译的测试 binary、对应 Cargo JSON
artifact、源码快照和一个新输出目录。仅支持固定的本地 fixture；不构建、不发送
付费模型请求，不保存原始 stdout/stderr 或环境变量。最多接受 64 条白名单 JSON，
单行最多 64KiB；未知 key/value、原始 URL/path/错误被拒绝并计数。

```powershell
# 先由宿主冻结并保存 pre-build 源码 SHA manifest、rustc -vV，随后构建：
cargo test --all-features --lib --no-run --message-format json -j 2 > artifacts.jsonl
python examples/diagnostics/capture_test.py --binary <artifact中的executable> `
  --artifact-json artifacts.jsonl --source-root <冻结的源码目录> `
  --case completed-stream --output <全新证据目录>
```

可选 case 为 database、durable-mcp、completed-stream、store-deadline-control；前两项
需要分别构建对应 integration test binary。源/二进制在运行前后都会计算 SHA，若
变化则采集器不返回成功；实际只选中一个测试才算有效。binary 必须匹配同一次
Cargo artifact 的 executable，且 fresh=false、源码路径位于给定快照。
若 Cargo 报 fresh=true，应在独立冻结快照更新 Rust 文件的 mtime 后重新构建，
不要清理其他任务共享的 target。Cargo 同时输出同名 lib/bin 时，应选择
`target.kind=["lib"]` 且 `profile.test=true` 的测试 executable。

回执保留源码树、binary、Cargo artifact、当前 rustc 输出及全部测试输出的 SHA，
不保留原始日志。源码 SHA 是采集时观察：必须和宿主 **构建前** 的源 manifest
一起保存才可证明精确编译来源；当前 rustc SHA 单独不能证明旧 ELF 的编译器。
运行返回非零、截断/拒绝计数、无诊断样本和 historical_root_cause=unknown 都保留，
不能因为后来通过而覆盖。采集器不能认证任意来历不明的 binary，请使用审阅过的
源码与 artifact。

## Linux MCP 新失败的测试专用探针

同源 Linux 首次全量还出现两项 MCP 失败：guard_controls 的 pending，以及
sql_failure_controls 的 create，均为 durable SQL owner unavailable/stale。
原日志没有当时的 mode、SQL 或调度/时钟数据，仍为 **unknown**；同时运行过其他
编译任务、Windows 通过或旧 ELF 孤立重跑通过，都不证明原因。

`tests/support/mcp_failure_probe.rs` 仅在测试中捕获原 panic，输出一次有界安全 JSON，
随后 resume 原 panic；原断言、700ms TTL、HTTP 超时和已有重试不变，生产库不变。
四个 MCP 测试流程均覆盖，包含早期 create/call/pending、恢复、ACK、容量和限制池。
阶段最多 32 条，保留固定结果类别，并明示 evicted_steps；服务端同步 fsync、4MiB
生成/格式化独立计时，记录 POST/GET/initialize 的数值计数，不记录正文或身份。

每个 case 只创建一个 20ms scheduler sampler，最多 32 条 monotonic elapsed /
SystemTime Unix ms / lateness 样本，明示 evicted_clocks。它不同时启用生产
TaskDiagnostics 的 sampler。工作前保存一次 DB now 读的 mono/wall 前后夹点；
失败后 abort sampler，再并发读取 session、registry 和可选 restricted pool，
每个诊断查询的 Tokio timeout 预算为 100ms。查询超时/错误明确标记，不拿本机时钟
伪造 DB now；运行时停顿会让 timeout 的实际墙钟等待超过预算，因此保留夹点。

时钟是相邻采样，不是原子换算；一次缺样本或采样间跳变后复原仍无法排除。
探针本身会改变少量调度/数据库负载，因此新探针的通过不能追认旧二进制的根因。
新探针与原失败 ELF/源码必须分别封存。新增 current-thread 850ms 阻塞控制是明确
注入：验证过期拒绝、调度证据、ring 上限、原 panic 保留及敏感 sentinel 不输出，
不是对上述历史失败的归因。

安全采集器另支持 mcp-guard、mcp-sql-failure、mcp-probe-control。固定控制的 Windows
证据见 [MCP 探针回执](acceptance/mcp-linux-diagnostics-20261129-v2.json)；Linux 新探针
验收由宿主单独运行，不能与原首次失败的结果合并。
