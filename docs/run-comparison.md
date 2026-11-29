# 普通运行的脱敏差异与错误阶段比较

`runtime::observability::compare_runs(&left, &right)` 是只读 SDK 函数，接受两个
普通 `RunState`，包含失败、待审批和未知结果；不要求先录制或成功 seal cassette。
它验证两份 checkpoint，返回版本化 `RunComparison`，不获取执行租约、不修复、
不结算预算、不调用模型或工具。SDK 宿主负责授权读取；函数不认证远程调用者。

```console
taskloom --config reviewed.json run-diff failed-run changed-run
```

CLI 先在同一已配置 store/scope 冷读两个 ID，不初始化 Application、模型、MCP、
embedding 或 telemetry。文件 store 无需模型密钥；SQL store 仍需数据库身份和
连接，其读取不迁移 schema。任一 ID 不存在或 checkpoint 不合法会失败，不能
将未读到的运行显示为“相同”。没有新增无鉴权 HTTP 路由。

输出包含两侧 revision、status、stop_reason、规范化错误阶段/代码、generation
用量与预算（包括 uncertain/in-flight）、工具未知数，以及配置、权限/审批策略、
工具定义、初始输入、完整消息和失败详情的 SHA-256。`changed_fields` 标记变化
字段；三个 `first_*_difference` 是消息、事件和工具步骤的首个差异索引。

这些索引比较完整持久记录，事件时间和审批审计变化也会算差异；它们不是自动
根因分析。`state_sha256` 可揭示未展开维度的变化。不同权限、模型或预算的运行
仍能诊断性比较，不代表同条件性能比较。

不输出原始运行 ID、模型/权限/工具名、prompt、工具参数/正文、provider continuation、
审批人的名字、错误原文或 endpoint；哈希并不使低熵数据不可猜测，也不认证来源。
错误阶段来自已验证的运行事件与 stop_reason，不能证明模型回答的事实正确性。

费用单位沿用各宿主配置的币种，不合并不同币种。generation 费用不含独立
embedding 或工具服务账单。`generation_usage_reported=false` 时，用量 0 不能当
作已知免费；预算 unknown/in-flight 原样保留，比较操作不退款或重新派发。

```console
cargo test --locked --features runtime --test runtime_comparison
cargo test --locked --features app --test app_doctor ordinary_run_diff_cli
```

验收将使用独立新回执绑定源码和实际测试日志，不沿用历史 v5 回执。
