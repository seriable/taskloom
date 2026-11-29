# 真实历史 SQL schema 的停机迁移与回退验收

本轮当前生产输入已有[独立复验回执](acceptance/source8-history-local-20261129-v1.json)：
Windows Rust1.99 实际重编译三版运行库，52 条原生命令退出为 0，四个关键状态
场景通过。schema1 项目 quota 的两项 unsupported 仍保留，所有恢复目标始终
admission closed；不等于四个目标均可直接重新开放服务。当前源快照的 159 项
生产字节与 source8 包一致；原历史回执不改标。

`examples/database/historical_schema_drill.py` 使用真实历史源码构建旧端，
不通过修改当前库的 `taskloom_meta.version` 模拟旧库。四个独立场景是
SQLite / PostgreSQL × schema 1 / schema 2。

| 版本 | 历史 commit | 旧端能力 |
| --- | --- | --- |
| schema 1 | `910a8954e7dc895fe2379f6327c7d5e003b12c3f` | SQL run、独立预算 journal、审批、会话、dataset identity |
| schema 2 | `8f681b02ee2d2ee4ec3bd76999af18bc858bc3ac` | 上述能力及项目 generation quota |
| schema 3 | 运行时冻结的当前源码 | 显式迁移、完整历史读取、审批审计、会话 CAS、新预算写入 |

每版运行库与测试 driver 都先冻结并记录 SHA-256，再构建独立保留的二进制。
历史生产源码不作修改。schema 1 没有项目 quota API，因此仅在该版本的测试
driver 中省去 quota 调用，并在结果中记录 `unsupported`。
Git archive 的旧文件时间会归一到构建时刻，避免共用 Cargo target 时将另一版
产物误判为 fresh；验收还要求实际重编译各版运行库。

## 验收顺序

1. 旧端执行自己的 `migrate`，写入真实旧 DDL、Envelope v1、RunState v2、
   Session v1。保存一个待审批的活跃会话、一个完成的对话，以及包含已消费、
   in-flight、uncertain 的独立预算；schema 2 同时初始化 quota 历史。
   通过旧版 identity API 创建真实用户和 token，私有 bearer 只保存在私有 fixture 文件。
2. 所有 writer 退出，核对活租约数为零，保存完整 SQLite 备份或 PostgreSQL
   `pg_dump`，然后由旧端跨进程冷读。
3. 当前端先拒绝未迁移库，再显式迁移。核对 dataset identity 与原记录的完整
   payload 字节未变，且新增 schema 3 的 queue 表。
4. 真正的旧二进制尝试读取、获取写 lease、读取会话及迁移 schema 3，必须拒绝；
   不为旧端补造版本栅栏。
5. 当前端核对审批 ticket，拒绝错误 ticket，审计一次显式拒绝并关闭会话；追加
   一个完成的会话 turn，并新增一笔备份后产生的 unknown 预算。另批准一个本地
   阻塞工具 fixture，实际 dispatch 后中断，再由 runtime cancellation 形成
   `ToolProgress::Uncertain`；不执行外部副作用。撤销旧 token 并禁用其用户，确认
   原 bearer 和缓存的 actor 都无法再授权。模型使用固定的本地 fixture。
6. 回退前再次保存最新完整库及所有最新预算 generation。每个 run 同时比较独立
   journal 和完整 run checkpoint 中的预算，取最高 generation；同代不同值必须
   拒绝，避免把已结算的新 checkpoint 回退成旧 journal 的 in-flight。把最初完整备份恢复到
   一个隔离目标；服务仍未开放。记录 point-in-time 恢复与最新状态的 RPO 差异，
   包括旧库会暂时恢复出已经被新端拒绝的 pending ticket。该目标不能直接准入。
7. 在隔离目标中用旧端原 identity API 精确重放撤销事件，再通过旧端 run lease、
   session manager 和预算 API 导入最新审批审计、未知工具状态、会话与预算。
   旧 manager 依次 begin/commit 或 abandon 已有最新 run 的 turn，保持 revision
   与 turn 数的结构约束和 append-only CAS；最终 revision 与完整 payload
   必须和最新快照相同。这里仅支持已存在 token 的 revoke 和用户 CAS，遇到无法
   精确保留的 identity 事件必须停止，保持 `admission_closed/manual_review_required`。
8. 旧端跨进程验证：曾经的 pending ticket 不能重新批准；最新明确拒绝及其审计、
   新会话内容、identity 撤销、unknown 工具状态全部和新端最新 payload 精确一致；
   恢复 unknown run 不 dispatch 工具，非幂等 `RetrySafe` 必须拒绝。然后核对全部
   预算和 schema 2 quota 聚合。测试过程中所有恢复目标始终没有开放服务。

该 fixture 的最终预算合计必须保留 committed 42、in-flight 13、uncertain 26
micros；uncertain 已包含在 committed 中。备份后新增的已知支出 3 与未知支出 19
以及 interrupted fixture 的已知模型支出 3 均必须保留。完整旧备份、最新备份和
关键状态 delta 全部保留，不通过降低 generation、
清空未知支出或缩短 lease TTL 让结果通过。

本轮复验逐项确认上述状态与数值；它们是本地定价夹具的 synthetic micros，
没有发送云模型请求。历史库生产源码未修改；schema1 仅在新增测试 driver 中
省去不存在的 quota API。新结果只覆盖 `database` feature 的四个关键状态场景，
不认证浏览器共享 session、ANN 新格式或任意可选状态的跨版本回退。

## 本地运行

当前脚本用于 Windows 本地验收，需要 Rust、Python 3.9+、包含上述历史 commit 的
Git 仓库、Docker CLI，以及已经运行的、明确归属本次验收的 PostgreSQL 容器。
脚本核对容器完整 ID、`taskloom.acceptance=four-area-20261129` label 和单一
loopback 端口，再创建独立 UUID 数据库。凭证 JSON 包含
`TASKLOOM_TEST_POSTGRES_URL`，只从私有文件读入进程环境，不写入公开回执。

```powershell
python examples/database/historical_schema_drill.py `
  --evidence-root D:\acceptance\schema-new-unique-directory `
  --target-dir D:\acceptance\cargo-target `
  --postgres-credentials D:\acceptance\private\credentials.json `
  --container-id $ownedContainerId
```

输出目录必须尚不存在。四项分母会保留 `passed`、`failed`、`notrun`；构建失败、
失败命令和后端拒绝均不会覆盖。每次运行保留 controller、源码清单、原始日志、
真实库、备份、二进制、状态快照、RPO 差异和 `receipt.json`。凭证文件、fixture bearer
和原始 Docker inspect
属于私有证据，分享时使用汇总回执。

## 证据边界

这验证停机后的显式 schema 迁移，以及上述 fixture 的最新关键状态兼容性。
单纯完整旧备份恢复只证明 point-in-time 数据恢复；旧 pending 审批可能因此复活。
只有预算 delta 的早期回执不能证明最新审批、会话或权限撤销已保留。
必须结合新的关键状态重放及负向授权验收判断，历史回执不覆盖。

schema 1 的旧
lease SQL 没有 schema 3 的事务内版本栅栏，因此不宣称支持跨 schema 热升级。
schema 1 原本也没有项目级 quota；回退后保留每 run 的完整预算 journal，但不能
把旧端描述为支持新端的项目级配额。即使其关键 payload 验收通过，schema 1 仍单列
`unsupported_gate_schema1_project_quota`，保持准入关闭并要求人工审查；
schema 2 的 fixture 兼容性通过也不会自动打开服务或代表任意生产数据兼容。
此脚本是受控验收 driver，不是对任意生产库
执行自动迁移或回退的运维命令。
