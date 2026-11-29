# 2026-11-30 预览源码更新

**中文** | [English](source-preview-20261130.en.md) | [完成核对](four-area-completion-audit.md)

本次更新面向 GitHub `main` 的早期开源预览源码。Rust package 仍为
`0.2.0-alpha.1`，默认 feature 仍为 `[]`，核心最低 Rust 版本为 1.86。
本轮源码核对结果见[发布前回执](acceptance/source-preview-20261130.json)；该回执
记录提交前检查，不冒充远程发布成功记录。
`main` 会继续变化；复现时应固定实际下载的 commit，并使用 `--locked`。
此前 [v0.2.0-alpha.1 tag](https://github.com/seriable/taskloom/releases/tag/v0.2.0-alpha.1)
保留原快照；本次更新不改写该 tag、旧发行附件或历史验收回执。

## 更新内容

- 加密共享 SQL 浏览器会话、显式代次刷新、实时撤权和跨实例注销；JWKS 更新由宿主审核。
- 当前身份可读的跨项目目录、队列/额度概览；切换身份时清除旧项目内容。
- SDK/App/CLI 的显式 HNSW/IVFFlat 索引管理，精确 revision/OID/定义绑定和未知提交核对。
- 首次 heartbeat 调度修复，有界任务阶段、SQL 时钟、租约及续租诊断。
- PostgreSQL 夹具按固定内容 digest 核对缓存，以已验证的不可变 image ID 运行，
  保留四项拒绝控制；没有可变 tag 回退。
- 中文默认文档及英文切换、完整业务案例、安装与运行控制的复现说明。

资料增量同步、显式来源授权、模型/工具边界回放和新分支仍保留原权限与预算合同。
未知模型费用和外部写入效果不自动清除或重放，模型不能扩大宿主授权。

## 已有验证的准确范围

| 范围 | 结果与限制 |
| --- | --- |
| 当前 159 项生产输入的完整回归 | Windows 623/0/56，Linux 完整复验 626/0/56（通过/失败/忽略）；Linux 首轮 2 项失败保留且未归因 |
| source9 安装 | 726 文件，Windows/Linux 实际 Rust1.86 重建，各 31 个安装/离线业务步骤；使用显式工具链和缓存，不是空操作系统验收 |
| 真实 Qwen 已知用例 | v3 7/8、v4 8/8，本次增量 34 次套餐调用；v4 不是新盲测或四框架重测 |
| 多用户/多副本本地运行 | 单机 2 用户/2 项目/2 API/4 worker，一小时 720/720 各一次；低速离线模型，不是生产推理吞吐 |
| 滚动与回退 | 共同 worker profile 的同 schema 滚动；历史 SQL 完整备份回退 4 项关键场景，schema1 quota 两项 unsupported，恢复后 admission 关闭 |
| TCP/容量控制 | 7/7；16 个健康任务各一次；另 1 个断连样本安全停止、业务成功 0、额外派发 0 |
| ANN | 52/52 受限控制，包含 12,001 个合成二维向量；保留稀疏 HNSW 漏召回，不推导高维/百万级检索能力 |

源码、二进制、feature 和编译器身份逐次记录，完整回归之后新增的测试探针另验。
本次文档整理没有改变 159 项生产输入，也没有新增真实模型请求。
证据入口见[本轮交付](framework-local-followup.md)、[源码安装](clean-source-installation.md)
和[中文验证说明](validation.md)。source9 私有候选与 GitHub main 提交是不同 Git
身份；生产输入一致不表示两个完整源码树或全部二进制相同。

## 使用与升级

先在可信源码目录核对 commit，再执行：

```console
git rev-parse HEAD
cargo install --path . --locked --features app
taskloom init /absolute/private/taskloom.json
taskloom new my-agent --template business --taskloom-path /absolute/path/to/taskloom
```

Windows 使用对应绝对路径。`init` 的目标文件须为新的私有文件；默认离线模型用于
验证接入。真实模型、数据库、OIDC、索引与工具均须按需配置，CLI 安装不授予额外权限。
完整模板运行、报告审批、恢复和受控回放命令见[入门模板](starter-projects.md)。

已有状态先按[兼容矩阵](source-compatibility-matrix.md)检查启用能力并完整备份。
SQL schema、浏览器会话、ANN 格式和来源 journal 分别核对；不能只根据 package
版本相同判断兼容。未知效果保持关闭，回退不自动恢复 admission；不要将新可选格式
直接交给旧二进制。具体流程见[历史 SQL 迁移](HISTORICAL_SCHEMA_MIGRATION.md)
和[同 schema 滚动](same-schema-rolling.md)。

## 本轮不作完成声明的项目

用户于 2026-11-30 要求暂缓独立人工评审，32 条私有材料仍未评分；原始失败、
未知用量、未运行和评审分母均保留。后续未见资料须另行冻结。
真实云身份/组织 IdP、生产 TLS、目标 Kubernetes、多物理机和长期生产 SLO
仍需选定并授权对应环境。本机 Keycloak/kind/HTTP fixture 不替代这些验收。
历史短租约及首次 Linux MCP owner 异常仍缺可归因现场，诊断和复测不追认旧原因。

本次只更新源码，不发布 crates.io/PyPI/npm，不创建新的维护者签名身份。
CI 配置保留自动回归入口；本地通过不代表托管 Actions 已成功运行。
