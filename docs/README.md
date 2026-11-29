# Taskloom 中文文档

**中文** | [English](README.en.md) | [返回项目首页](../README.md)

## 从这里开始

本轮新增能力、623/626 项完整回归及未关闭的失败边界见[本轮交付清单](framework-local-followup.md)。

1. 按[项目首页](../README.md#快速开始)安装 Rust 依赖或 CLI。
2. 用[入门模板](starter-projects.md)创建 research、knowledge、approval 或 business 项目。
   模板默认使用内置的确定性离线模型，不需要下载模型或填写 API 密钥。
3. 跑通导入、检索、报告、审批与恢复后，再按自己的配置接入真实模型和工具。

## 按使用场景阅读

| 你要做什么 | 中文说明 |
| --- | --- |
| 编写 Agent，控制步骤、工具和预算 | [运行时](agent-runtime.md) · [持久运行与审批](durable-runs.md) |
| 编排多个步骤和评审返工 | [工作流与 PEER](workflows.md) |
| 导入资料、检索并返回原文引用 | [知识库与引用](knowledge.md) · [来源加载与重排](retrieval-extensions.md) |
| 让资料更新、删除和恢复进入索引 | [增量来源同步](app-source-sync.md) · [pgvector](pgvector.md) |
| 保存经审核的长期记忆 | [长期记忆](long-term-memory.md) · [私有会话](private-sessions.md) · [语义记忆](semantic-memory.md) |
| 分发技能、模板和连接器 | [技能包](skill-packages.md) · [应用中的签名技能](app-signed-skills.md) |
| 接入 MCP 服务和资源 | [HTTP 工具](mcp.md) · [stdio 与资源](mcp-extensions.md) · [持久 HTTP 恢复](mcp-durable-recovery.md) |
| 使用 CLI、HTTP API 或工作台 | [应用指南](application.md) · [跨项目工作台](project-console.md) · [Python/TypeScript SDK](client-sdks.md) |
| 将状态放进 SQLite/PostgreSQL | [SQL 存储](sql-storage.md) · [历史版本迁移](HISTORICAL_SCHEMA_MIGRATION.md) |
| 选择模型协议和凭据来源 | [原生 Provider](native-providers.md) · [云凭据](native-credentials.md) · [身份交换](native-identity-exchanges.md) |
| 排查失败、比较运行或录制回放 | [本机自检](local-doctor.md) · [租约/超时诊断](stability-diagnostics.md) · [运行比较](run-comparison.md) · [受控回放](runtime-cassettes.md) |
| 部署服务、配置登录和监控 | [部署](production-deployment.md) · [OIDC 登录](login-service.md) · [运行指标](operational-metrics.md) |
| 复现本机 Kubernetes/Keycloak 验收 | [Kubernetes](local-kubernetes-acceptance.md) · [Keycloak](local-keycloak-acceptance.md) |
| 查看实际测试和对应范围 | [验证结果与复现](validation.md) · [Rust 框架对照](rust-framework-comparison.md) · [真实模型业务回归](rust-known-regression.md) |
| 准备源码包并检查兼容性 | [源码安装](clean-source-installation.md) · [兼容矩阵](source-compatibility-matrix.md) · [发行准备](source-release-preparation.md) |

## 文档语言与原始记录

上述主要指南提供中文正文。带 `English` 的入口进入对应英文版本；部分扩展协议
尚只有英文资料，会在链接文字中标注“英文”。API、配置字段和代码示例保留原名，
方便对照 Rust 源码。

验收 JSON 是机器可读记录，建议先读[中文验证摘要](validation.md)。体积很大的
历史 JSON 在 GitHub 上可能无法预览，不能把页面未渲染当成没有测试记录。

修改代码或文档前，请阅读[贡献指南](../CONTRIBUTING.md)。
