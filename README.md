# taskloom

[![CI](https://github.com/seriable/taskloom/actions/workflows/ci.yml/badge.svg)](https://github.com/seriable/taskloom/actions/workflows/ci.yml)

**中文 | [English](README.en.md)**

一个面向 Rust 的类型化 LLM 任务与 Agent 运行时。Taskloom 将模型调用、预算、重试、审批、工具权限、持久化恢复和来源引用放进可审计的执行契约中。

从[入门模板](docs/starter-projects.md)开始，可运行资料入库、检索回答、带来源的报告、精确审批和业务写入的完整案例。框架提供[资料增量同步](docs/app-source-sync.md)、[pgvector](docs/pgvector.md)、[显式云身份](docs/native-identity-exchanges.md)和[受控边界回放](docs/runtime-cassettes.md)，按需启用。

## 快速开始

```toml
[dependencies]
taskloom = { git = "https://github.com/seriable/taskloom", branch = "main", features = ["openai"] }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

```rust
use std::sync::Arc;
use taskloom::openai::OpenAiCompatible;
use taskloom::{json_value, Agent, Environment, Gateway, GatewayTransport, PromptTask, Protocol, TaskSpec};

#[tokio::main]
async fn main() -> Result<(), taskloom::TaskError> {
    let gateway = Arc::new(Gateway::default());
    let provider = OpenAiCompatible::new(
        "https://api.openai.com/v1",
        std::env::var("OPENAI_API_KEY").expect("OPENAI_API_KEY is required"),
    );
    let transport = GatewayTransport::new(gateway, provider);
    let environment = Environment::new();
    let agent = Agent::new(&transport, &environment);
    let task = PromptTask::new(
        "summary",
        TaskSpec::new("gpt-4o-mini", Protocol::ResilientJson, 0.2, 400),
        r#"Summarize in one sentence. Answer {"summary":"..."}."#,
        "Taskloom runs typed LLM tasks with fallbacks and replay.",
        json_value,
    );
    println!("{}", agent.run(&task).await?);
    Ok(())
}
```

要求 Rust **1.86 或更高版本**。想运行本地 CLI/API/UI，可执行：

```bash
cargo install --path . --locked --features app
taskloom init taskloom.json
```

默认 `features = []`，因此只使用类型化任务的用户不需要引入运行时、数据库或应用依赖。已有 `AgentTask` API 保持兼容。

从完整项目开始，可在源码目录执行（将路径替换为实际绝对路径）：

```bash
taskloom new my-agent --template research --taskloom-path /absolute/path/to/taskloom
```

另有 `knowledge`、`approval` 模板，包含独立运行、持久状态、精确审批、失败轨迹和只读历史回放。
默认离线模型用于确认接入；真实模型需显式配置。见[入门项目](docs/starter-projects.md)。

## 能力概览

| 能力 | 说明 |
| --- | --- |
| 类型化任务 | `AgentTask` / `PromptTask`，结构化输出校验、模型链和可靠 JSON 协议。 |
| 网关与预算 | 超预算请求在发送前拒绝；支持超时、取消、熔断、重试、降级、账本和 Provider 用量。 |
| Agent 运行时 | 工具调用、Schema 校验、显式权限、执行事件、模型/工具/时间上限。 |
| 持久化协作 | 检查点、精确输入审批、会话、上下文压缩、并行/条件 DAG、PEER 评审返工。 |
| 安全恢复 | 预算先于派发持久化；未知用量和未知外部效果保留，不静默重放。外部服务不参与事务，因此不承诺通用 exactly-once。 |
| 研究与引用 | 文档导入、网页/PDF、lexical/embedding/hybrid 检索、来源定位、引用原文校验。 |
| 长期记忆 | 有来源候选、人工审核、冲突更新、编辑、遗忘和作用域隔离；模型不能授予权限。 |
| 技能与连接器 | 版本化数据包、依赖/凭证名声明、宿主授权、MCP 示例和可恢复外部写入。 |
| 观测与产品 | 父子 Trace、默认关闭的 OTLP、诊断/评测视图、CLI/API/UI 工作流编辑和运行恢复。 |
| 服务化 | SQLite/PostgreSQL、身份/角色、项目隔离、配额、事务队列、跨进程 worker、lease fencing。 |

完整功能和配置入口见：

- [运行时指南](docs/agent-runtime.md) · [持久化运行](docs/durable-runs.md) · [工作流](docs/workflows.md)
- [检索与研究](docs/knowledge.md) · [长期记忆](docs/long-term-memory.md) · [技能包](docs/skill-packages.md)
- [MCP 集成](docs/mcp.md) · [应用/API/UI](docs/application.md) · [SQL 存储](docs/sql-storage.md)
- [框架对照](docs/reviews/framework-comparison-20261128.md)
- 本轮扩展：[原生 Provider](docs/native-providers.md) · [检索与 Rerank](docs/retrieval-extensions.md) · [私有会话](docs/private-sessions.md) · [OIDC 登录](docs/login-service.md) · [部署](docs/production-deployment.md) · [Python/TypeScript SDK](docs/client-sdks.md)
- Rust 生态对齐：[原生流式与推理续接](docs/native-providers.md#原生流式与推理续接) · [SigV4 / ADC 凭据](docs/native-credentials.md) · [四个完整模板](docs/starter-projects.md) · [Rust 框架可复现对照](docs/rust-framework-comparison.md)
- 2026-11-29：[v5基线交付](docs/four-area-delivery.md) · [基线回执](docs/acceptance/four-area-local-20261129.json) · [v6后续验收](docs/four-area-followup.md)。新增普通run比较、零派发doctor、来源授权迁移和评分profile预检；Windows601通过、Linux复验604通过（各42忽略，首轮Linux超时保留）。有界真实模型四框架各7/8，不据此宣称总体领先。真实云身份、独立人工、长期SLO和历史短租约归因仍待验收。
- v6补验：[汇总回执](docs/acceptance/four-area-followup-local-20261129.json)。两平台Rust1.86完整编译检查通过；最终源码pgvector真实TCP两项通过、Keycloak公开CLI30项、kind应用17项/Helm6项通过；单机离线一小时720/720完成一次、0失败。各组件开发配置与生产验收边界另列。

## 对照结论和边界

Taskloom 的重点是精确审批、宿主权限、预算预留、未知副作用处理、SQL 队列和恢复契约。LangGraph、DeerFlow、agentUniverse、CrewAI 和 LlamaIndex 在模型/数据连接器、模板、Python 生态、托管部署、可视化调试和社区规模上更成熟。

新增 Rust 对照使用同一 `qwen3.8-max`、五道工具任务和共同评测上限，Taskloom、Rig、Swiftide、ADK-Rust 均为 5/5；平台、原生参数和恢复合同的差异见[完整结果](docs/rust-framework-comparison.md)，不用于总体质量或速度排名。

此前其他框架的有限实验仍保留：Taskloom 1/3、LangGraph 2/3、agentUniverse PEER 0/1、DeerFlow 0/1；另有 Taskloom/LangGraph 同条件算术均 2/5 的批次。提示、任务、适配器、检索和重试条件不同，不能跨批次推导排名，也不能把引用匹配当作事实正确性。

当前明确限制包括：

- 已有显式reranker、DOCX/XLSX/PPTX、CSV/JSONL/UTF-8邮件、SQL/对象快照、Qdrant和受限英中OCR；格式子集、费用和来源边界见[检索扩展](docs/retrieval-extensions.md)，不能推导广泛语料效果；
- MCP 已有stdio/resources、宿主审核回调、固定OAuth/PKCE和显式SSE GET；独立[SQL持久恢复SDK](docs/mcp-durable-recovery.md)只恢复原session，拒绝该模式的callbacks，不自动重POST或核销未知工具效果；
- 已提供可选多用户工作台、私有记忆/会话和 OIDC/PKCE 本地验证；真实外部 IdP、多副本私有调度仍待验收；
- 指定旧新二进制的[同schema滚动回退](docs/same-schema-rolling.md)、本地故障与[实际监控](docs/operational-metrics.md)分别有受限演练；真实多机分区、跨schema热升级、自动扩缩容和生产长期SLO仍不能由此推出；
- 当前是 Rust 核心和本地预览，不等同于成熟的托管控制面、插件注册表或 Python 多包生态。

源码发行的[兼容矩阵](docs/source-compatibility-matrix.md)和[checksum/签名验证准备](docs/source-release-preparation.md)
单独记录发行边界；离线测试密钥不会作为维护者身份发布。

## 验证与贡献

最新完整 Rust 回归为 Windows **601通过/0失败/42忽略**、Linux **604通过/0失败/42忽略**；忽略项目与显式外部控制分别记录。最新完整源码候选已在 Windows/Linux 上使用 Rust 1.86 实际重建，并通过 business 完整案例，见[源码包验收](docs/acceptance/source-package-local-20261129-v7.json)。各批次的源码身份、历史失败和适用范围保留在回执中。GitHub Actions 用于自动回归检查。

运行测试：

```bash
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-features
cargo doc --locked --no-deps --all-features
```

请阅读[贡献指南](CONTRIBUTING.md)。不要提交 API 密钥、环境文件、录制数据、模型权重或本地缓存。英文完整说明见 [README.en.md](README.en.md)。

## 许可证

MIT 或 Apache-2.0，详见仓库中的 `LICENSE-MIT` 和 `LICENSE-APACHE`。
