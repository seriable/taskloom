# Rust 生态对齐交付

本批次对应三项工作：原生模型接入深度、开发者入门体验、可复现的 Rust 框架对照。
这是代码和明确环境下的验收，不是对所有模型、云身份、框架能力的全面认证。

| 项目 | 已交付 | 验收入口 |
| --- | --- | --- |
| 模型接入 | Responses/Gemini/Vertex/Azure SSE，Bedrock 二进制事件流；显式推理续接；AWS env/shared-file SigV4、Vertex ADC 刷新；App 配置及审阅入口 | [协议](native-providers.md)、[认证](native-credentials.md)；`native_providers`、`native_credentials`、`native_bedrock_stream`、`native_stream_budget` 测试 |
| 开发体验 | `taskloom new` 的 research/knowledge/approval 三模板；持久状态、精确审批、独立恢复、引用校验、失败轨迹、只读历史回放 | [指南](starter-projects.md)、[三模板跨进程回执](acceptance/starter-projects-20261129.json) |
| Rust 对照 | Rig/Swiftide/ADK-Rust/Taskloom 独立原生 adapter，冻结任务/源码/锁文件与构建快照；区分协议 fixture、真实模型、审批/恢复 | [可复现对照及实际结果](rust-framework-comparison.md) |

## 模型路径的安全边界

所有生成沿用原来的派发前预算预留。流式文本是待验证的片段，不能触发工具；工具
参数完整聚合后仍需 schema、权限和精确审批。断流时的中间计数不作为最终账单；
已确认的最终用量被冻结，非法后置事件不能把账单替换为零。

推理状态显式启用，绑定协议、模型、端点和配置来源；检查点中的原始签名/加密状态
作为私有模型数据处理。旧默认 JSON 保持；Rust 运行时结构体字面量的新增默认字段
迁移见协议文档。默认 feature 仍为空，MSRV 仍为 Rust 1.86。

## 比较结果应如何解读

初轮真实 `qwen3.8-max` 算术对照中，Rig、ADK-Rust 和 Taskloom 均为 5/5，各用
11 次模型请求、6 次工具调用。Swiftide 在 Linux/WSL 上也为 5/5（11 次请求、6 次工具），
Taskloom 最终源码还单独复验 5/5。本批次实际共 55 次套餐模型调用。平台和原生参数
差异均记录，不把跨平台耗时做性能排名。这个小样本没有
独立检索、真实业务副作用、长期任务质量或统计意义上的性能排名。

评测工具施加的共同调用/工具/时间上限属于外围设施，不算任何框架的原生治理能力。
原生审批和故障恢复另列各自验收合同，不能把不同测试的通过数量当作横向排名。
保留旧失败、环境故障和未执行状态；详细源码/构建/模型证据以对照回执为准。

## 尚未证明的内容

- 真实 AWS/GCP/Azure 账号、区域、配额及所有模型兼容；完整 STS/SSO/workload identity/Entra 自动身份链。
- 图片、实时音视频、所有供应商的推理参数和协议扩展。
- 任意程序的确定性重执行；模板的 replay 是归档历史播放，零模型/工具派发。
- 生产长期 SLO、多区域可用性，以及任务质量或速度优于其他框架。

本批次检查、原始失败与最终受支持范围汇总在
[本地验收回执](acceptance/rust-parity-local-20261129.json)。
