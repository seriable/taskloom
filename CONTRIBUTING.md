<a id="contributing"></a>
# 贡献指南

**中文** | [English](CONTRIBUTING.en.md)

Taskloom 是带可选 Agent 运行时的 Rust 类型化 LLM 任务执行器。
任务自己的业务逻辑应留在执行、网关和 Provider 层之外。运行时能力构建在单任务
核心之上，已有单任务用户无需启用运行时依赖。

## 本地检查

使用 Rust 1.86 或更新版本。提交 Pull Request 前运行：

```text
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-features
cargo doc --locked --no-deps --all-features
```

CI 覆盖 Linux、Windows、最低 Rust 版本、独立 feature、离线示例和 crate 打包。
普通测试使用 fake provider 或本机 HTTP 服务，不应依赖 API 凭据。
修改重试、deadline、取消、计费、cache 身份或录制行为时，应保留相应回归控制，
并为新增公共 API 补充文档。

运行时变更还需检查派发权限、工具调用关联、执行限制、中断后的副作用以及模型
支出预留。历史阶段验收标准见[开发路线（英文）](docs/agent-roadmap.md)。
应用变更应保持无需 Provider 的只读命令、API 认证、派发前持久化，以及来源数据
按文本渲染的规则。MCP、Provider 和应用测试使用本机 HTTP fixture 与确定性模型。

`app_approval` 示例可用于人工 UI 验收，并执行一次真实本机写入；它明确指定的
状态目录须位于提交的源码制品之外。

## 问题反馈和敏感数据

不要提交 API 密钥、本机环境文件、录制记录或缓存的客户数据。
普通问题可通过 GitHub Issues 提交，并附最小复现。
敏感漏洞请使用仓库 Security 页的私有漏洞报告，不要将凭据或利用细节放进公开 Issue。

## 许可证

贡献遵循仓库附带的 MIT 或 Apache-2.0 双许可证。
