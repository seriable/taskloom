# 真实断网、worker 替换与容量演练

`examples/operations/network_capacity_drill.py` 在**自建且带所有权回执的
PostgreSQL fixture**上运行真实 Taskloom 进程。模型端为明确标记的本机 HTTP
协议夹具，云模型请求为 0；结果验证运行机制，不能用于模型质量排名。

## 运行门槛

- POSIX 主机，以及两份明确批准 SHA 的旧、新构建见证。脚本复用
  [同 schema 滚动门槛](same-schema-rolling.md)，校验冻结源码、真实 ELF、
  compiler、schema 3、版本与运行进程 `/proc/PID/exe`。
- 同一数据库必须已完成指定的滚动演练，并保留其未知预算/效果控制。
  网络演练没有 migration 调用，前后核对 schema、dataset identity 和未知
  namespace 的 records、leases、jobs、bindings 原始行。
- 配额管理程序来自明确校验 SHA 的旧 archive；只为本次 owned fixture 的
  `network-drill` tenant 设置独立项目。数据库连接凭据通过私有文件/进程
  环境传入，不能放入公开命令、日志或开源包。

调用需要提供 `--old-report` / `--old-report-sha`、`--new-report` /
`--new-report-sha`、`--admin` / `--admin-sha`、`--postgres-fixture` 与
`--rolling-report`，并指定尚不存在的独立输出目录。所有权、来源或上轮
结果校验失败时必须终止；不能靠修改 lease epoch 或预算行让演练通过。

## 实际 1 → 2 → 1 与替换

1. 一个 worker 持有任务 A 的真实 SQL lease 和已发出的 HTTP 请求，任务 B
   留在队列中；启动第二个不同 PID，等待它实际认领 B 并发出请求。
2. 释放 A 的已知结果，确认完成后向空闲的第一个 worker 发送 SIGTERM。
   必须退出码 0；强杀清理不算 graceful drain。
3. 留存第二个 worker，释放 B 并再提交 14 个任务。共 16 个健康任务必须
   全部 completed，各恰好一次 claim 和一次对应 HTTP 请求。

排队、执行和总时长来自全部任务的数据库事件：enqueue→claim、
claim→finish、enqueue→finish。任何失败、缺失或时间顺序异常都会使整轮
失败，不能删除慢样本或只统计成功子集。报告保留 `expected_jobs`、
`completed`、`failed`、HTTP 总数与每个分布的 `samples`。

## 真正切断连接与保守恢复

`OwnedTcpProxy` 仅转发到固定 loopback PostgreSQL 端口，不记录 SQL、
凭据或数据包内容。隔离动作会关闭已有客户端/上游 socket，并拒绝新连接；
恢复只允许新建连接，不会复活旧连接。这是实际网络 I/O 故障。

- 故障项目只允许一个 outstanding attempt。原 worker 已持久化预算与项目
  配额预留、并发出请求后，关闭真实 DB 连接，再释放之前已发出的夹具结果。
- 控制端通过直接 owned DB 连接提交 backlog；经过隔离代理的新 worker
  必须失败且不能发出模型请求。原 owner 必须非零退出并保留未知状态。
- 等待数据库时钟上的 lease 真正过期，恢复网络，启动一个 successor。
  记录数据库实际分配的新 owner 和更高 epoch，**不注入 epoch**。
- 一个短暂 `SELECT … FOR UPDATE` 配额行锁仅让很快结束的 successor lease
  有机会被观测，不构成网络故障，也不更改 owner、epoch 或预算。
- successor 必须保留原 run/job 的 unknown attempt；原零价格调用依旧
  消耗次数预算，项目 uncertain attempt 为 1，in-flight 为 0。原 job 在
  第二次认领后安全 stopped，backlog 从未认领，故障请求总数仍为 1。

这轮恢复的分母是 **1 个恢复到保留预算安全停止的样本**，预期成功任务
完成数为 **0**。它不能描述为任务自动恢复成功或业务可用性 SLO。未知工具
效果控制仍只 cold-read，外部 append 文件仍恰好一行；不会自动重放或退款。

## 已有验收与边界

2026-11-28 首轮本机验收 7/7 顶层检查通过：健康任务 16/16、HTTP 16 次，
另一个故障 HTTP 1 次；实际关闭 4 条连接并拒绝 6 次新连接。原 owner
epoch 1，successor epoch 2；断网到安全停止 12023 ms，网络恢复到安全停止
2112 ms。这些是有显式响应门控、真实 SQL 与进程调度的有限样本。

该历史轮次绑定的 ELF SHA 为
`73848f49be9305d2c56b115c0d9f85ef3d62b0aac36b9ca5ec37682db2b4d6bf`，
是 durable MCP 增量前冻结的候选。后续最终源码/ELF 必须单独建立见证并重跑，
不能把该结果转贴为新二进制已通过。

durable MCP 与文档多样性增量冻结后，已对最终 ELF
`8e996d20152f57f6c134f7ffc463555c2bdb12b1fb00c2d728231786f532dcf2`
建立独立源码见证、完成前置滚动矩阵并重新运行本演练：7/7 检查通过，
16/16 健康任务、16 次 HTTP，故障 HTTP 仍为 1 次、恢复后额外请求为 0。
本轮实际切断 3 条连接并拒绝 6 次新连接，epoch 1→2；断网到安全停止
12463 ms，恢复到安全停止 2418 ms。排队/执行/总时长的分母均完整保留 16。
报告位于 ignored `target/network-capacity-final-20261128-1/`；unknown
预算/效果未退款或重放，仍只计 1 个安全停止样本、0 个成功恢复完成任务。
全部 owned 进程/代理已停止；指定 PostgreSQL 容器及匿名数据卷已按
ID、nonce label、image 校验后删除，未触碰其他 fixture。

这是单台物理主机上的真实进程、SQLite/PG 滚动前置和 PostgreSQL TCP 故障
演练；不证明多主机分区、数据库 HA、Kubernetes HPA、跨 schema 升级、长期
负载容量或生产 SLO。结果与逐项 SQL/进程日志留在本地 ignored `target/`；
输出目录和容器只能按本次所有权回执清理。

## 当前生产输入的独立配对复验

2026-11-29，当前 159 项生产输入另建独立配对场景：在同一新增 PostgreSQL
夹具中先执行完整滚动前置（全局 3/3、SQLite/PG 各 13/13），再保留原未知状态
与实际 effect 文件运行本演练。首份独立 source8 滚动结果继续保留，没有重算或覆盖。

[本轮回执](acceptance/source8-network-local-20261129-v1.json)记录 7/7 控制通过：
16/16 健康任务各完成一次，HTTP 16 次；另外 1 个断连样本实际观察 epoch 1→2，
原 worker 失权退出，新 owner 保留 uncertain attempt=1 后安全停止，新增模型派发
0、backlog claim 0。这个故障样本的业务成功完成数仍为 **0**，不是 17 个任务成功。
健康任务端到端 p95 8418ms，完整保留 16 个样本；排队、显式响应门控、SQL 和
本轮工具连接桥接均影响时延，不作跨版本性能比较或生产 SLO 声明。

复现时先按[滚动指南](same-schema-rolling.md)准备实际 old/new Rust1.95 见证、
当前故障 ELF 和新 fixture，完成前置后保持该容器运行，再执行：

```sh
python3 examples/operations/network_capacity_drill.py /ABS/NEW-network-run \
  --old-report /ABS/old/report.json --old-report-sha REVIEWED_OLD_REPORT_SHA \
  --new-report /ABS/new-witness.json --new-report-sha REVIEWED_NEW_REPORT_SHA \
  --admin /ABS/old/cargo-target/debug/examples/multiuser_host \
  --admin-sha REVIEWED_OLD_ADMIN_SHA \
  --postgres-fixture /ABS/SAME-LIVE-fixture \
  --rolling-report /ABS/NEW-rolling-run/report.json
python3 examples/database/postgres_fixture.py remove /ABS/SAME-LIVE-fixture
```

不要先清理前置容器再拼接数据库或未知状态。本轮所有任务进程、代理、临时 Unix
socket、新建夹具和匿名测试卷均已清理；共享旧 PG 继续停止，缓存和 CLI ISO 已
卸载，私有 SQL/凭据归档不发布。此前 WSL socket 预检和镜像短引用预检失败分别
保留，均在任务派发前发生。

夹具工具另修正镜像引用解析：通过规范 `docker.io/library/postgres@sha256:…`
查找，继续要求原精确 RepoDigest，随后使用校验过的不可变 image ID 执行
`--pull never`。没有可变 tag fallback；4 项标准库拒绝控制验证错误摘要、缺失/
非列表摘要和无效执行 ID 均在创建容器前被拒绝。运行 `python -S tests/postgres_fixture.py`
即可复核。该运维 helper 修正在旧 source8 归档外，回执单独绑定其字节身份。

本轮使用桌面应用随附、校验本机分发包 checksum 的 Docker29.8.2 Linux CLI，
通过任务私有、0600/0700 的 Unix socket 连接已核对的 Windows named pipe 引擎，
不记录传输内容，也未更改全局 CLI/daemon/上下文。此桥接是验收环境工具，不是
框架运行时服务或权限 fallback；普通复现可使用已有可用的 POSIX Docker Linux 引擎。
