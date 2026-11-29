[中文](framework-comparison-20261128.md) | [English](framework-comparison-20261128.en.md)

<a id="taskloom-versus-deerflow-and-agentuniverse"></a>
# Taskloom 与 DeerFlow、agentUniverse 的对照

本对照使用 2026-11-28 通过只读 GitHub API 获取的快照，描述公开仓库事实以及已有、
附带适用条件的适配器证据，不是基准排名。GitHub star、issue 数量和 README 声明
都不能作为产品质量的测量。

<a id="public-repository-snapshot"></a>
## 公开仓库快照

| 项目 | 官方仓库 | 默认分支 / 精确 HEAD | 最近列出的 tag | 许可证 | API 快照 |
| --- | --- | --- | --- | --- | --- |
| DeerFlow | [bytedance/deer-flow](https://github.com/bytedance/deer-flow) | `main` / [`75e4c790299fc3148c89ff6a3ce49d427c8285fd`](https://github.com/bytedance/deer-flow/commit/75e4c790299fc3148c89ff6a3ce49d427c8285fd) | `v2.2.0` | MIT | 85,891 stars、12,132 forks、976 个开放 issue |
| agentUniverse | [agentuniverse-ai/agentUniverse](https://github.com/agentuniverse-ai/agentUniverse) | `master` / [`f69b130bacaa784289ec8dc2a9798d122cd8fe5a`](https://github.com/agentuniverse-ai/agentUniverse/commit/f69b130bacaa784289ec8dc2a9798d122cd8fe5a) | `v0.0.19.1` | Apache-2.0 | 2,436 stars、500 forks、2,424 个开放 issue |
| Taskloom | [seriable/taskloom](https://github.com/seriable/taskloom) | `main` 上的 [`f98fc77ca0fc72343855428ae0f20ce5fc9bc84b`](https://github.com/seriable/taskloom/commit/f98fc77ca0fc72343855428ae0f20ce5fc9bc84b) | 已核实 main 仅发布源码 | MIT OR Apache-2.0 | GitHub 活跃度不构成质量比较 |

公开元数据快照和原始文件保留在 `target/official-framework-comparison-20261128/`。
被忽略的 `target/` 文件是本次审阅的证据；若发布后仍要复现相关声明，应在发布前
将证据复制到经过脱敏的发行回执中。

官方公开来源：

- [审阅时 `main` HEAD 上的 DeerFlow README](https://github.com/bytedance/deer-flow/blob/75e4c790299fc3148c89ff6a3ce49d427c8285fd/README.md)
- [DeerFlow 安全指南](https://github.com/bytedance/deer-flow/blob/75e4c790299fc3148c89ff6a3ce49d427c8285fd/docs/guide/security.md)
- [DeerFlow 子 agent 指南](https://github.com/bytedance/deer-flow/blob/75e4c790299fc3148c89ff6a3ce49d427c8285fd/docs/guide/subagents.md)
- [DeerFlow 记忆指南](https://github.com/bytedance/deer-flow/blob/75e4c790299fc3148c89ff6a3ce49d427c8285fd/docs/guide/memory.md)
- [审阅时 `master` HEAD 上的 agentUniverse README](https://github.com/agentuniverse-ai/agentUniverse/blob/f69b130bacaa784289ec8dc2a9798d122cd8fe5a/README.md)
- [agentUniverse 多 agent 教程](https://github.com/agentuniverse-ai/agentUniverse/blob/f69b130bacaa784289ec8dc2a9798d122cd8fe5a/docs/guidebook/en/Get_Start/4.Building_Typical_Multi-Agent_App.md)

<a id="what-the-public-projects-advertise"></a>
## 公开项目声明的能力

DeerFlow 2.0 将自身描述为基于 LangGraph 和 LangChain 构建的 super-agent harness。
其 README 介绍 Docker 或本地快速开始、Web 网关、文件系统和感知沙箱的执行、记忆、
技能、MCP、子 agent、agent 团队、定时任务、浏览器控制、项目、文件预览和可观测性。
文档明确警告：命令和文件工具存在危险；网关管理员账户等同于宿主代码执行权限；
运行时审批默认关闭。这些是文档声明的能力和安全条件，仅凭 README 不能证明每种
部署模式都已经验证。

agentUniverse 将自身描述为 Python 3.10+ 多 agent 框架。其 README 介绍 PEER
（Plan、Execute、Express、Review）与 DOE 模式、可配置模型服务、工具、知识库/RAG、
记忆、MCP 发布/使用、基于 OpenTelemetry 的可观测性框架、可视化工作流画布，以及
基于 pip 的快速开始。其公开文档以模式和应用为中心，没有像 Taskloom 一样呈现
相同的持久化队列、精确审批日志、不确定 effect 记账或 Rust/MSRV 合同。

Taskloom 的源码合同不同。它是一个 Rust 库/运行时，具有最小默认 feature 集，
以及可选的 `runtime`、`database`、`telemetry`、MCP、research、sandbox 和 app
能力。当前源码文档描述了类型化任务、精确工具审批、持久化 run/workflow/session
记录、SQL 队列与 fencing、派发前预留日志、保守的 unknown 记账、与来源绑定的输出
验证、本地 embedding 支出台账、词法/混合检索、记忆 CAS/擦除控制，以及有界的
sandbox/MCP/app 接口。路线图和验收回执明确将广泛检索质量、独立语义真值、生产
持续时间的 SLO、多用户服务/负载验收，以及部分 P2 服务门槛列为尚未完成。

<a id="confirmed-gaps-where-the-public-projects-are-ahead"></a>
## 已确认的差距：其他公开项目领先的方面

1. **开箱即用的产品功能。** DeerFlow 当前提供 Web 网关/UI、Docker 部署、终端
   工作台、项目/文档架、渠道、定时任务、浏览器控制、文件预览和嵌入式 Python
   客户端。Taskloom 有本地 API/UI 和 CLI，但尚未达到 DeerFlow 的集成产品功能
   或部署生态规模。对于希望直接使用完整应用的开源用户，这是具体的范围差距。
2. **沙箱和长时编排的易用性。** DeerFlow 公开文档介绍了多个沙箱提供方、技能、
   子 agent/线程历史和 agent 团队。Taskloom 有明确的有界沙箱及工作流/运行时
   基础能力，但其路线图仍将库/运行时能力与完善的多用户服务、可视化工作流产品
   分开看待。
3. **可视化和领域模式入门。** agentUniverse 提供 Python 应用脚手架、PEER/DOE
   模式工厂、可视化画布说明和广泛的模型服务示例。Taskloom 的类型化 Rust API
   和显式合同更严格，但入门材料及模式目录较小，应用作者需要自行组装更多内容。
4. **社区成熟度和发行信号。** DeerFlow 的公开社区规模显著更大，v2 tag 发布活跃；
   agentUniverse 有较成熟的 Python 包/tag 历史。Taskloom 处于更早阶段，应先发布
   干净的 release、可复现的验收回执和面向贡献者的快速开始，再谈成熟度。

这些差距是产品/生态比较，不表示其他项目实现了更强的持久性或安全不变量。它们的
README 功能列表同样不能证明生产正确性。

<a id="areas-where-taskloom-is-differentiated"></a>
## Taskloom 的差异化能力

Taskloom 最突出的差异是显式记录失败与权限边界：精确操作审批、模型服务派发前的
持久化预留、丢失响应后的不确定性保留、不静默重放非幂等 effect、队列/运行时
fence，以及与来源绑定的最终输出合同。DeerFlow 公开安全指南则警告审批默认关闭；
这是有意义的文档配置差异，不能据此声称每个 DeerFlow 部署都不安全。

Taskloom 还公开了最小 Rust 库 feature 边界和 MSRV 合同，而受审阅的公开 README
更强调应用配置。这有助于嵌入方控制依赖和权限，同时也增加组装完整产品所需的工作。
Taskloom 的 embedding/索引支出台账、SQL 队列和精确来源检查，是由源码/测试支持的
实现声明；README 对比不能证明它们与竞争项目的内部实现等价。

<a id="existing-same-model-evidence-and-its-limits"></a>
## 已有同模型证据及其局限

仓库中附带适用条件的适配器回执，使用共同的本地 Qwen3-4B 模型/语料和声明的
输出/费用条件，运行了选定的 Taskloom、agentUniverse 和 DeerFlow 场景。它们可以
用于观察生命周期，不构成总体排名：

- 对应的 agentUniverse PEER 适配器完成了原生角色执行，但其来源/预留验收门槛为
  `0/1`；Taskloom 对应的 PEER 用例也失败了。该适配器中的其他 DAG 用例不可比较。
- DeerFlow 的自然研究适配器完成检索和一次格式修复，但因未出现委派的
  analyst/reviewer 角色而得到 `0/1`。这是自然研究与显式 DAG 合同不匹配，
  不能据此推断 DeerFlow 普遍不具备委派能力。
- 附带适用条件的 LangGraph 对照完成 2/3 个用例，但其 graph 和 I/O 条件处理与
  原生产品不同。

已有对照报告明确记录了不同的封装、提示、修复策略、重试、原生生命周期控制和
检索适配器。没有任何结果支持“Taskloom 整体更强”。一个小规模同模型套件不能
作为质量、速度、成本、可靠性或生态成熟度的基准。

<a id="recommended-open-source-priorities"></a>
## 建议的开源优先事项

下一版应按以下顺序补齐差距：发布可复现的 release/快速开始及脱敏验收回执；提供
清晰的生产部署方案，包括认证、数据库、队列 worker、升级和负载限制；改善应用
层面的入门体验，增加可视化/工作流示例；突出说明沙箱威胁边界和默认审批；增加
更大规模、经过独立审阅的检索与语义质量评测。继续清楚展示已有的持久性/权限
不变量，作为项目的特色价值，同时明确标记不受支持的功能比较和仅适用于适配器的
基准结果。
