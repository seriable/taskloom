# 四项改进完成核对

**中文** | [English](four-area-completion-audit.en.md) | [逐项路线图](four-area-roadmap.md)

核对日期：2026-11-29。代码与现有本地验收已交付，整个 Goal 尚未完成。
本页核对已有证据，没有新增模型调用或重跑测试；各回执保留自己的源码、二进制、
feature、平台和失败分母。机器可读的文件绑定见[核对回执](acceptance/four-area-completion-audit-20261129.json)。

| 约定范围 | 已有交付 | 尚不能勾选完成 |
| --- | --- | --- |
| 生态与完整案例 | 入库→检索→报告→精确审批→一次本地写入；增量同步/删除恢复、来源授权迁移、pgvector、显式云身份实现 | 选定真实云账号、工作负载身份、组织 IdP 与生产 TLS 的互操作验收 |
| 开发者入门与调试 | 配置自检、隔离 HOME 安装、失败阶段与运行比较、模型/工具边界回放、修改后新分支 | 历史异常的因果定位仍未取得；回放范围不包括任意 Rust 程序 |
| 效果与原生框架对照 | 冻结 dev/test、四类任务、四框架原生适配与相同故障边界；保留失败、未知和未运行 | 独立人工、未见资料与更广泛真实业务评价；v4 已知问题回归不用于框架排名 |
| 源码交付与运行 | source9 的 726 文件、双平台 Rust1.86 各 31 步；当前运行时一小时 720/720；滚动、历史 SQL 完整备份回退和 TCP/容量控制 | 多物理机、生产长期 SLO、跨 schema 热升级及新增可选状态的兼容验收 |

## 真实模型已经测试

已使用用户指定的 `qwen3.8-max`：v3 为 7/8，修订输入契约后的 v4 为 8/8，
本次增量共 34 次套餐请求。这里的 34 次不包含更早的四框架 82 次请求。
旧失败没有覆盖；v4 只在 Taskloom/Windows 运行，其他框架未按 v4 重测。
详见[已知问题回归](rust-known-regression.md)。现有证据核对不需要重新提供密钥。

## 继续完成所需的条件

1. **实际独立评审与未见资料**：指定私有评审包含 32 条真实答复，manifest
   仍为 `pending-human-review`、导入数为 0。需由独立评审者填写并返回本人评分，
   再按[人工评审流程](human-review.md)核对和导入；agent 不代写人工评价。
   未见资料需在调参前另行冻结，现有已知问题不能重新命名为盲测。
2. **明确选定的外部验收环境**：需要获授权的真实云/组织身份、生产 TLS 及
   目标 Kubernetes/多机环境。此前授权范围是“先完成代码与本地验收”；本机
   Keycloak、kind 和 HTTP fixture 的通过不等于上述环境已经验收，不能自行采用
   本机其他工程的云凭据或创建收费基础设施。
3. **多机与长期运行合同**：先确定目标拓扑、负载、时长、失败条件和 SLO，再在
   对应环境运行。已完成的一小时属于单机低速离线控制，不证明饱和吞吐或生产 SLO。
4. **历史失败的可归因现场**：600/700ms、早期 Linux 2s、Windows session
   Conflict 和本轮首轮 Linux MCP owner 失败仍缺足够现场记录。已加诊断，
   首次 heartbeat 缺陷也已修复；受控复现与通过复测均不能反推旧失败的原因。
   若再次出现，保留原日志、源/ELF 身份、SQL epoch/时钟/expiry、调度及阶段采样，
   按[稳定性诊断](stability-diagnostics.md)继续定位。

这四项是继续验收的条件，不是要求重新配置 Qwen。高维/百万级 ANN、API/SSO
控制面滚动与任意新旧可选状态回退也没有获得通用保证，范围见[兼容矩阵](source-compatibility-matrix.md)。
GitHub/注册表发布需另有明确指令，不属于本次 Goal 的完成条件。

## 证据与复现入口

- [本轮生产代码、完整回归和组件验收](framework-local-followup.md)
- [四类任务与原生对照](four-area-delivery.md)、[后续控制](four-area-followup.md)
- [源码包安装](clean-source-installation.md)、[一小时运行](four-area-operations.md)
- [共同 worker 契约滚动](same-schema-rolling.md)、[历史 SQL 迁移](HISTORICAL_SCHEMA_MIGRATION.md)、[TCP/容量](network-capacity-drills.md)

当前核对页和回执是 source9 冻结之后的独立附录，没有改写已封存的源码包或旧回执。
