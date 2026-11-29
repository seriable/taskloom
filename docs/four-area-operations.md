# 本批源码安装与有限负载验收

用实际源码归档验证安装，步骤见[干净安装](clean-source-installation.md)。
归档/manifest/checksum由严格raw Git profile生成，安装器先核对外部pin的manifest
hash、完整归档、文件、模式和Git tree，再提取并离线构建。使用显式已有的
Cargo依赖缓存和已安装toolchain，不把准备缓存冒充空机器无需依赖。

本地中间候选保留了两个真实失败：Windows把App文本导入摘要误当JSON，安装器
已改成检查退出码再读取持久knowledge核对原文；Linux缓存缺失可选依赖的离线
索引，补入已有本地缓存后重验。原失败目录不覆盖，不能将其计为通过。

## 两个用户、项目与 API 副本

```powershell
# 使用自己明确授权的、可丢弃的loopback PostgreSQL测试库；URL只放私有环境。
python examples/operations/four_area_soak.py `
  --out D:/acceptance/soak-NEW `
  --source D:/acceptance/frozen-source `
  --taskloom D:/acceptance/bin/taskloom.exe `
  --admin D:/acceptance/bin/multiuser_host.exe `
  --seconds 180 --database-url-env TASKLOOM_SOAK_DATABASE_URL
```

两个binary须从所列冻结source实际构建：

```sh
cargo build --locked --all-features --bin taskloom --example multiuser_host
```

使用可丢弃测试库，因为该工具会显式迁移runtime schema、创建UUID项目/身份、
quota与queue policy；只停止自己启动的子进程，保留数据库和私有bearer/log供
检查。输出目录必须不存在，不能将私有测试目录上传为源码。

派发前保存contract：2用户、2项目、2API进程、4worker进程，每项目running上限2、
open上限16、lease10秒、每秒每项目提交1任务、排空60秒、意外错误预算0、
单请求10秒上限。随后测量实际提交身份、跨项目拒绝、进程存活和任务完成一次。
输出记录实际观测running/open峰值，不以配置数字冒充已达并发。

`soak-final-v4`的180秒运行实际360/360完成一次，p95 68.217ms、max915.183ms；
观测每项目running/open峰值均1，没有达到配置的running2/open16。因此它是持续
低速有界控制测试，不能称饱和容量、24小时长稳或生产SLO；离线模型不证明
真实推理吞吐。后续不同源码候选的结果必须保留自己的contract与binary hash。

最终`soak-final-v5`独立重验同一冻结合同：180.001秒，360/360完成一次，意外错误0，
p50 26.133ms、p95 250.690ms、max1022.619ms；running峰值每项目1，open峰值2/1。
保留v4与v5两次结果，不能选择较小延迟充当最终候选表现。最终源码身份、原始
contract/receipt的SHA见[总回执](acceptance/four-area-local-20261129.json)。

## 独立一小时合同

后续新增`local-one-hour-v1`，必须完整运行3600秒，不能缩短后沿用该profile名称。
使用与上例不同的新输出目录和独立测试库，在原参数基础上改为：

```powershell
python examples/operations/four_area_soak.py `
  --out D:/acceptance/one-hour-NEW `
  --source D:/acceptance/frozen-source `
  --taskloom D:/acceptance/bin/taskloom.exe `
  --admin D:/acceptance/bin/multiuser_host.exe `
  --seconds 3600 --profile local-one-hour-v1 `
  --database-url-env TASKLOOM_SOAK_DATABASE_URL
```

仍为2用户/2项目/2API/4worker，改为每项目每10秒1任务，预期各360、共720任务。
运行前冻结controller/source/binary及合同hash；每10秒采样六个自有进程的RSS与
handles/fds，按首个样本比较峰值增长。每进程RSS增长上限256MiB、handles/fds增长
上限256，单请求上限10秒、持续窗口超出上限60秒、意外错误预算0。
输出`acceptance.json`同时保留所有检查、任务分母、资源样本hash和实际延迟；
`progress.json`仅为观测，不可代替进程终态和完整验收。

不同源码的各次一小时运行分别记录在[后续验收](four-area-followup.md)，
不能把旧binary结果追认为新binary通过。这个离线低速单机合同用于发现持续运行
异常，不能证明饱和吞吐、真实模型推理容量、24小时长稳或生产SLO。

最终source6实际运行3600.002秒，720/720任务各完成一次、0失败，p50 32.565ms、
p95 59.990ms、max171.835ms；六个进程资源增长全部符合冻结门槛。
两个项目观测running/open峰值各1，仍未达到配置上限。独立数据库和完整日志保留；
所有使用者结束后，仅核对完整ID/label停止自建PG容器，不删除数据。
源码、binary、合同及样本hash见[后续总回执](acceptance/four-area-followup-local-20261129.json)。

## 本轮公共 CLI 与项目目录控制

新增独立脚本 `examples/operations/four_area_soak_v2.py`，保留上述 v1 和旧回执。
API 改由公共入口 `taskloom service-serve` 启动，开启 console，并检查两个 API
副本对两个用户返回的 `/api/projects` 仅含本人有权限的已注册项目、角色正确且
`Cache-Control: no-store`。排空后再检查 `/api/projects/overview` 的任务数和 open=0。

两个可执行文件必须来自同一份已冻结源码，启动前传入调用者核对的 SHA-256。
业务子进程使用系统环境白名单及显式 fixture 数据库变量；模型仍为 offline，
不读取模型账户额度。首次静态 `init` 只生成默认配置；该脚本不是操作系统网络沙箱。
控制脚本和源码归档分别 pin，不能把归档外的新脚本冒充归档内容。

```powershell
python examples/operations/four_area_soak_v2.py `
  --out D:/acceptance/public-cli-NEW `
  --source D:/acceptance/frozen-source `
  --taskloom D:/acceptance/bin/taskloom.exe `
  --taskloom-sha256 REVIEWED_TASKLOOM_SHA256 `
  --admin D:/acceptance/bin/multiuser_host.exe `
  --admin-sha256 REVIEWED_ADMIN_SHA256 `
  --seconds 60 --profile finite-v2 `
  --database-url-env TASKLOOM_SOAK_DATABASE_URL
```

`finite-v2` 仅接受 60..600 秒。`local-one-hour-v2` 必须同时传 `--seconds 3600`，
保持与 v1 一小时合同相同的 720 任务分母、六进程资源门槛和排空时间。
任务编号绑定项目，仍实际检查每任务 `attempts=1`；配置 running2/open16 不代表
达到该并发。成功、失败、未运行及资源观测分别记录，不覆盖旧 campaign。

本轮 source8 的 60 秒有限控制已完成：120/120 任务各一次，0 失败，p95
68.511ms、max 160.534ms；两项目实际 running/open 峰值均 1。首次准备阶段曾
因 PostgreSQL 尚在启动而拒绝 CREATE，公共控制器没有启动、模型和任务派发均为 0；
该失败保留。后续新增只读 readiness admission，使用新的独立数据库再测，
不重试或覆盖原 CREATE。

同一 source8 运行时的独立 `local-one-hour-v2` 已实际完成 **3600.002 秒**：
720/720 任务各完成一次、0 失败；p50 32.974ms、p95 65.992ms、max 537.306ms。
两个副本的项目目录/角色隔离和排空后的概览均通过。共 362 组、每组 6 个进程的
资源样本；各进程 RSS 峰值增长 6,987,776–11,165,696 字节，句柄峰值增长
12–153，低于冻结的 256MiB/256 门槛。实际 running/open 峰值每项目仍为 1，
不是饱和并发或生产 SLO。

[本轮公共 CLI 回执](acceptance/source8-public-cli-local-20261129-v2.json)分别绑定
有限控制、一小时合同、source8 等价的 159 项生产输入、两份可执行文件及归档外
控制脚本。首次数据库准备失败保留，不并入通过次数。原合同中的环境过滤字段
仅指业务 CLI/API/worker 子进程；静态 `init` 继承控制器环境，此例外在回执中单列，
不声称全进程凭据隔离或 OS 网络沙箱。六个子进程均已退出，确认没有其他数据库
客户端后，自有 PG 容器恢复本轮开始前的停止状态，数据库及诊断数据保留。

## 独立背压、滚动与断网

冻结v5的原`examples/database/queue_load.py`在SQLite和实际PostgreSQL各通过14/14控制，
每后端48任务各一次，另有暂停任务跨服务重启后显式恢复，共49次已结算离线尝试。
4worker参与，实际事件峰值为SQLite running3/open24、PostgreSQL running4/open24；
队列满409、绕过admission409、跨scope403、身份绑定、重启后撤销401均通过。
这是独立于180秒低速测试的背压验收，不是生产吞吐排名。

Linux同schema3使用旧commit`0ae4bca0b5e85ca052f419a8fe0de0560c23fac3`与v5
实际不同ELF、相同Rust1.95，滚动/回退全局3/3、两后端各13/13，实际健康夹具
请求各13次。沿用[原滚动脚本](same-schema-rolling.md)的全部门槛；未改变TTL、
权限、unknown和兼容检查，不包含跨schema热升级。

[网络/容量演练](network-capacity-drills.md)7/7，健康容量16任务全部完成，
另有独立断网恢复样本1：原epoch1→继任2，保留未知预算后安全停止，成功任务0、
额外模型派发0。安全停止与成功恢复分别记录，不能合并为17任务成功。
本轮自有生产演练容器已移除、评测image已卸载；私有tar含fixture凭据，仅存本机。

数据库断连/租约拒绝、未知effect及真实模型是独立控制，不用健康负载替代：
[SQL诊断](sql-lease-diagnostics.md)、[四类原生故障/效果](rust-four-area-evaluation.md)、
[实际模型回执](acceptance/rust-four-area-live-20261129.json)。

原两次短TTL失败缺少当时续租I/O/调度/DB时钟记录，仍未归因；新注入故障与旧
测试重跑通过都不能追认其根因。TTL、失权即拒绝与未知不自动重放的规则保留。
本机真实Keycloak及kind的公开验收入口见[后续验收](four-area-followup.md)；
真实云身份/组织IdP、生产Kubernetes、多机故障和独立人工判断仍需对应环境。
