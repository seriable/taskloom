# 四项差距改进 Goal

创建日期：2026-11-29。父线程 Goal 已 active；本文件是本轮实现与验收清单。
起点为上一批 Rust 生态交付后的本地工作区（尚未提交），不得覆盖或改写
`rust-parity-local-20261129.json`、`rust-framework-comparison-20261129.json`
和旧批次的失败/通过记录。本轮新增独立回执，代码与测试分别记录身份。

最新[完成核对](four-area-completion-audit.md)按四项约定区分已交付与剩余验收，
并记录继续完成所需的具体外部条件；现有 Qwen 回归结果可继续使用，无需重复调用。

2026-11-30：按用户要求暂缓人工评审，继续源码整理与 GitHub main 更新。
暂缓不等于人工验收通过；下方历史清单和原回执保留。当前更新范围见
[预览源码更新说明](source-preview-20261130.md)，真实外部环境验收仍需对应条件。

## 不变合同

- 最小默认 feature 为空，核心 Rust 1.86，保留 AgentTask 与旧默认 JSON。
- 宿主授权的模型、工具、数据源与云身份显式绑定，不由模型/文档扩大权限。
- 派发前持久预算预留；未知计费/副作用不得自动退款、重试或重放。
- 本地 fixture、机器标签、人工标签、真实云、真实多机证据分开。
- 未完成的测试保留分母；未知/失败/未运行不能改写为通过。
- 构建放 D 盘、关闭 debug/incremental；E 源码盘低于 3 GiB 时暂停新增大写入。
  WSL 自有挂载的创建、使用、同步、导出和卸载必须在同一调用中完成。
- 本 Goal 不含推送 GitHub、发布注册表或创建收费基础设施。

## 本轮新增实现与证据

后续完整范围见[本轮交付清单](framework-local-followup.md)，不覆盖下方 v5/v6
历史记录：加密共享 SQL 浏览器会话及显式 refresh、HNSW/IVFFlat 管理和检索、
按当前身份隔离的跨项目目录/概览、首次 heartbeat 调度修复及安全诊断均已有
源码绑定的本地验证。Windows 完整回归 623/0/56，Linux 完整复验 626/0/56
（通过/失败/忽略）；首轮两项 Linux 租约失败保留且未归因。

本轮 source8 源码包在 Windows/Linux 用 Rust 1.86 实际重建，安装及离线业务
各 31 个命令；[独立安装回执](acceptance/source-package-local-20261129-v8.json)
绑定全部 718 文件及私有候选身份。新公共 CLI 有限控制 120/120 任务各完成一次；
独立一小时又完成 3600.002 秒、720/720 任务各一次、0 失败，目录/概览及六进程
资源门槛通过，见[独立回执](acceptance/source8-public-cli-local-20261129-v2.json)。
共同 worker profile 另完成同 schema 滚动/回退：全局 3/3、SQLite/PG 各 13/13，
实际 old/new Rust1.95 ELF 和未知不恢复门槛均保留，见[独立回执](acceptance/source8-rolling-local-20261129-v1.json)。
历史 SQL 迁移/完整备份回退也有当前生产输入的独立复验：Windows Rust1.99 重建
三版库，4 个关键状态场景通过，schema1 quota 两项 unsupported、所有目标关闭，
见[独立回执](acceptance/source8-history-local-20261129-v1.json)。
当前 CLI 再完成新配对 TCP/容量控制 7/7：16 个健康任务各一次，另 1 个断连
样本 epoch1→2 后安全停止，业务成功 0、额外派发 0，见[独立回执](acceptance/source8-network-local-20261129-v1.json)。
镜像 helper 的规范引用/不可变 ID 修正在旧归档外，原内容 pin 与 4 项拒绝控制保留。
后续 source9 完整包已包含这项修复及测试/CI 检查，726 个文件在 Windows/Linux
用 Rust1.86 实际重建、各 31 个安装/业务步骤通过，见[独立回执](acceptance/source-package-local-20261129-v9.json)。
此前 source8 与各组件的身份保留，不重算旧命令或把不同二进制/feature 混为一次验收。
旧一小时、Kubernetes/Keycloak、更早迁移/灾备仍保留原身份；单机离线低速结果
不推导生产 SLO，worker 复验不代表 API/SSO 控制面滚动兼容。

真实 Qwen 已知问题回归 v4 为 8/8，17 次请求；v3 的 7/8、原 v2 四框架结果和
18 个冻结输入均保留。v4 看过失败后补充了输入契约，其他框架未按 v4 再测，
不算新盲测或框架领先证据。真实组织/云、多机/生产 SLO、独立人工与历史失败
因果定位仍未完成，Goal 不能因本地测试数增加而勾选完成。

## 此前取得的本地证据（v5/v6）

本地候选v5与验收已封存，见[交付清单](four-area-delivery.md)和
[基线回执](acceptance/four-area-local-20261129.json)；新增实现及v6验收见
[后续验收](four-area-followup.md)。下列勾选只表示对应实现/测量
已完成，不表示所有测试通过或外部验收完成；Goal仍active。历史回执保留原身份。

| 分项 | 实现与已经运行的控制 | 尚需单列 |
| --- | --- | --- |
| 统一案例 | business模板，同run检索→报告→完整参数审批→固定本地写入；Windows/Linux四模板分进程、record/replay/branch及源码包重建通过；复制审批状态换目标目录拒绝 | 真实模型质量不由offline证明 |
| 增量与来源 | App generation、清空/恢复、live reader、固定清单/有限watch；新增同dataset精确来源授权迁移、撤销最后来源、旧watch失权及SQL双owner fencing，文件/SQLite/真实PG均有控制 | source冲突需显式迁移；不自动rebase，跨对象不宣称同一事务 |
| pgvector | SDK/App真实PG16.15/vector0.8.7代际CAS、隔离、clear、精确reconcile；新增真实TCP提交前断连与提交后确认丢失两项控制，独立SQL见证且不重复嵌入/发布 | 云PG/TLS及生产容量未认证；live reader仍只支持local |
| 云身份 | STS/SSO缓存、Google external account、Entra：27项HTTP/密码学控制及1.86/Clippy通过 | 真实云账号/外部IdP，不能用fixture勾选互操作 |
| 调试回放 | 5项实际分进程/OS kill控制通过；四模板两平台边界回放/新分支通过；business源码包两平台安装通过 | 不宣称任意Rust代码可确定重执行 |
| 四类评测 | 四框架dev16/16、冻结fixture32/32；故障10/16通过、2失败、4unknown；真实qwen四者各7/8、合计82请求；历史分母保留 | 独立人工/盲测未验；真实失败保留，不能从合成小样本推导通用质量排名 |
| SQL诊断 | 按需hash/epoch/DB时钟/expiry/续租耗时/lateness/分类；SQLite7项+真实PG smoke通过，旧短TTL原值复验通过 | 原两次历史短TTL失败仍未归因，新故障注入不追认其根因 |
| 负载 | 最终v5源码180s、2用户/2项目/2API/4worker、360任务完成一次，p95 250.690ms；独立背压两后端各14/14；滚动全局3/3、两后端各13/13；网络容量7/7 | 180s低速未饱和；背压峰值running3/4、open24仍非真实推理吞吐；断网样本是安全停止，非业务成功；不等于24h/多机/生产SLO |

实现细节见[资料同步](app-source-sync.md)、[pgvector](pgvector.md)、
[身份交换](native-identity-exchanges.md)、[边界回放](runtime-cassettes.md)、
[按模型版本的兼容性](model-compatibility.md)。

## 1. 生态与完整案例

- [x] 资料入库→检索→带证据报告→精确审批→业务写入的统一案例及跨进程验收。
- [x] App 的索引增量更新：保留完整旧 snapshot、只嵌入变化 chunks、删除/清空、
  版本 CAS、取消/崩溃恢复、未知费用和明确的发布/读取边界。
- [x] 宿主显式授权的 source sync：固定来源、版本/内容 hash、更新删除、
  并发变更与失败恢复；不把安装 source 当自动取得读文件/网络权限。
- [x] pgvector SDK 与 App 路径，namespace/model/index 绑定，参数化 SQL、
  发布/清理及恢复合同，实际 PostgreSQL+pgvector 验收单列。
- [x] 显式 AWS STS/SSO、Google external-account/workload identity、Azure Entra
  获取/刷新实现及27项本地 HTTP/密码学控制；实际云账号兼容仍未验收。
- [x] 按具体模型版本记录 generation/tools/stream/reasoning/cancel/usage 兼容，
  未测试的参数或云身份不能靠通用接口名称宣称支持。

## 2. 开发者入门与调试

- [x] 配置自检、可操作失败信息；隔离HOME的Windows/Linux源码安装与离线完整案例。
- [x] 有界真实模型任务已运行，28/32通过；首次任务失败保留记录，不算全数通过。
- [x] 模型/工具边界受控 record/replay：持久 dispatch intent、完整结果、
  原全局序列与来源/配置绑定；回放零真实模型/真实写入。
- [x] pending/未知效果、记录不完整、schema/权限/输入/source 改变均拒绝重放。
- [x] 运行差异与错误阶段比较；受控修改后创建新 run，不复制旧审批或宽化权限。
- [x] 保留已有历史播放入口的准确说明，不冒称任意 Rust 程序确定性重执行。
- [x] CLI/示例及真实分进程录制、回放、分歧和新审批控制。

## 3. 效果与同行对照

- [x] 知识库、多步研究、受控业务、长任务四类数据；dev/test 分开冻结，
  数据/标签/评分/分母变更生成新版本，不在同一测试集上调参后宣称未见效果。
- [x] 程序真值、模型辅助评分和独立人工判断显式区分；本轮没有独立人工标签。
- [x] 原生 Rig/Swiftide/ADK/Taskloom 适配，同模型/输入/工具权限/请求与输出上限；
  平台和原生参数差异保留，无法等价比较的能力显式记录。
- [x] 已执行同故障边界：参数变更审批、工具派发前强杀、效果已发生而 ACK 丢失、
  模型连接中断；不同恢复能力不由外围工具代为补齐。
- [x] 实际 wire、工具效果、费用/未知计数、源快照/锁/二进制、耗时与失败回执。
- [x] 有界真实模型测试82次请求；28通过/4失败。故障10通过/2失败/4未知均保留。
- [ ] 独立人工/盲评与更广泛真实语料；未运行环境保留未验收。

## 4. 源码发行与生产验证

- [x] 清晰版本、API/持久状态兼容、迁移/回滚与源码 checksums；未签名本地候选。
- [x] 真实历史schema1/2二进制创建SQLite/PG旧状态，显式迁移至3及完整备份回退；
  四项关键状态控制通过，最新撤销/拒绝/unknown及预算保留，恢复后admission关闭。
  schema1项目quota不支持，不能自动重新开放服务。
- [x] 干净Windows/Linux源码包安装/统一案例，Linux同schema3旧新实际ELF滚动/回退。
- [x] SQL续租诊断：owner/epoch/DB clock/expiry/renew I/O延迟和失败分类；
  受控故障、实际TCP断网、原短TTL重跑；保留过期即失权，不改写历史根因。
- [ ] 取得原两次600ms/700ms失败的可归因证据；当前仍unattributed。
- [x] 本地多用户/多副本、积压/背压、数据库断连、180秒有限负载；先冻结合同，
  保留结果与失败，不把短测试称为长期生产SLO。
- [x] 实际本机Keycloak软件公开CLI30项控制；真实kind公开CLI17项应用/6项Helm控制，
  源码与binary明确pin、自有资源清理；开发loopback/私有CA/单物理机限制另列。
- [x] 最终source6独立完整一小时、720/720任务一次、0失败，六进程资源增长在冻结
  门槛内；保持单机离线低速范围，不替代下一项生产SLO。
- [ ] 长期生产SLO、多机分区及跨schema热升级的对应环境验收。
- [ ] 外部 IdP、真实云账号、Kubernetes 和独立人工评价用对应环境完成；
  缺失条件明确列为待验收，不能勾选整项完成。

## 执行顺序

先冻结小型真实场景和评分合同；生态/凭据与受控回放独立开发；统一案例串联后，
执行当前代码的 Windows/Linux、源码发行和故障验收。新回执须同时指向代码与
实际测试输入，保留失败历史。完成所有已约定实现与对应真实验收后才完成 Goal。
