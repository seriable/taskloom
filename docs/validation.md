# 验证结果与复现

**中文** | [English](validation.en.md) | [文档导航](README.md)

本页将验收记录整理为可阅读的说明。每项结果绑定其回执中的源码候选、工具、
测试输入和运行环境；后来修改文档不会让旧记录自动变成新提交的实测结果。

## 已完成的本地验证

| 范围 | 实际结果 | 阅读入口 |
| --- | --- | --- |
| Windows 完整 Rust 回归 | 601 通过、0 失败、42 忽略 | [后续验收说明](four-area-followup.md) |
| Linux 完整 Rust 回归 | 完整复验 604 通过、0 失败、42 忽略；首次 2 秒超时记录保留 | [后续验收说明](four-area-followup.md) |
| Rust 1.86 | Windows/Linux 完整 feature/target 编译检查；Linux 核心库 64 项测试通过 | [兼容性范围](source-compatibility-matrix.md) |
| 完整源码包安装 | Windows/Linux 使用 Rust 1.86 实际重建；business 各执行 31 个命令步骤，包含预期的拒绝控制 | [安装步骤](clean-source-installation.md) |
| 增量资料与授权迁移 | 更新、删除、清空、恢复、来源撤权及文件/SQL 控制 | [来源同步](app-source-sync.md) · [授权迁移](source-authorization.md) |
| pgvector 提交边界 | 提交前断连、提交后确认丢失两项真实 TCP 控制通过 | [pgvector 验证](pgvector.md#后续真实-tcp-提交边界控制) |
| 历史数据库迁移与回退 | SQLite/PG × schema 1/2，共 4 项关键状态控制通过，恢复后的入口保持关闭 | [迁移手册](HISTORICAL_SCHEMA_MIGRATION.md) |
| 本机 Kubernetes | 应用 17 项、Helm 6 项通过 | [复现步骤](local-kubernetes-acceptance.md) |
| 本机 Keycloak | 30 项控制通过；1 项不适用 | [复现步骤](local-keycloak-acceptance.md) |
| 单机离线一小时 | 720/720 任务完成一次、0 失败；资源增长在事前门槛内 | [操作步骤与限制](four-area-operations.md) |

忽略项目单独保留。需要数据库、容器、外部程序或人工参与的测试，按相应指南明确
提供条件后再执行。单机 fixture 和有限负载的结果用于确认对应接入、状态和恢复契约。

## 模型与框架对照

实际 `qwen3.8-max` 四框架冻结任务共 28/32 通过，82 次 API 请求；失败和具体
调用条件保留在[模型兼容性说明](model-compatibility.md)。这份小型数据不能提供
总体效果排名。

冻结 profile v2 的 Windows 三框架质量 fixture 为 24/24，故障控制为
8 通过、1 失败、3 未知。后续 Linux Swiftide/Taskloom 的质量 fixture 为 16/16，
故障控制为 5 通过、1 失败、2 未知。各平台、不同批次及 fixture/真实模型结果分开
记录，见[四类原生评测](rust-four-area-evaluation.md)和[事前封存规则](rust-evaluation-profile-v2.md)。

## 自己运行检查

在仓库根目录执行，不需要模型密钥：

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-features
cargo doc --locked --no-deps --all-features
```

真实数据库、容器、云账户和模型请求有各自的显式配置与费用边界，请使用上表
对应手册的复现命令。独立人工评分见[人工评审流程](human-review.md)。

## 原始记录

下列链接明确指向机器可读 JSON，适合下载或程序核对，不作为入门说明：

- [完整源码包验收 JSON](acceptance/source-package-local-20261129-v7.json?raw=1)。
- [后续本地验收 JSON](acceptance/four-area-followup-local-20261129.json?raw=1)。
- [Linux 原生对照 JSON](acceptance/rust-evaluation-profile-v2-linux-20261129.json?raw=1)。
- [Kubernetes 验收 JSON](acceptance/kubernetes-local-cli-20261129-v1.json?raw=1)。

更早的记录保存在[验收目录](acceptance/)。部分历史文件约 9 MB，GitHub 网页可能
不能渲染完整内容，可使用 Raw/Download 获取文件。历史失败不删除，也不由后续
重跑通过来推断其原因。

真实云身份、组织 IdP、独立人工、未见语料、多机与长期生产 SLO 仍按对应实际
环境验收；历史短租约和首次 Linux 超时的根因仍未确认。
