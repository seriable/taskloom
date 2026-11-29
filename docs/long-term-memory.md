[中文](long-term-memory.md) | [English](long-term-memory.en.md)

<a id="reviewed-cross-session-memory"></a>
# 经过审阅的跨会话记忆

SDK 需要启用 `runtime`，本地 API/CLI 需要启用 `app`。记忆为可选能力，与对话历史、
知识语料和模型支出分开管理。最小默认 feature 集与类型化 `AgentTask` API 保持不变。

<a id="host-configuration-and-access"></a>
## 宿主配置与访问

将以下片段加入完整应用配置：

```json
{
  "memory": {
    "scope": {"tenant":"local", "project":"assistant", "owner":"alice"},
    "actor": "local-operator",
    "curate": true,
    "recall": {"max_items":8, "max_bytes":16384, "include_preferences":true}
  }
}
```

scope 和经过身份认证的 actor 由宿主选择。API/模型输入不能选择 tenant、project、
owner、actor，也不能选择 curator 授权。`curate` 默认是 false；reader 可以查看和
召回自己的命名空间，但不能提取、审阅、编辑或遗忘。缺少这个可选配置项时，记忆
处于禁用状态。提取还要求配置 `limits.max_cost_micros`，以及所选模型的明确价格。
聊天结束后不会自动提取记忆。

SDK 应在对调用方完成身份认证和授权之后，才构造 `MemoryAccess::reader` 或
`MemoryAccess::curator`。这个类型特意不支持反序列化。`MemoryManager` 接收该访问
对象，不再接受第二个由调用方自行选择的 scope。`MemoryStore` 是可信持久化接口；
直接调用其原始方法不是授权 API。必须保护对应文件系统。

当前本地应用仍使用单个 bearer 认证的操作者。记忆命名空间隔离**不能**为 session、
run 或应用其余部分提供多用户授权。P2 的认证服务 scope 和数据库工作仍是独立交付
门槛。

<a id="extraction-and-review"></a>
## 提取与审阅

选择成功且已关闭的会话轮次。宿主加载该会话，并选择其中实际的 User 消息。
Assistant/工具回复、未结束或失败的轮次，以及此前召回的记忆，都不能作为来源。
对于使用记忆的轮次，只有原始 `request` 字段可以作为来源；注入的记录不会成为
新的用户证言。

配置的原生模型最多提出十六条 `{kind,key,value,quote}` 记录。`kind` 为 `fact` 或
`preference`；`key` 是长度受限的小写语义槽，例如 `language` 或 `project.runtime`。
来源 session、turn/run/message 身份及指纹由宿主填写，宿主还会检查逐字引文。
模型输出不能提供归属或权限字段。提取子运行没有工具，使用严格的 JSON/schema
验证，在派发前持久化预留模型支出，并按常规规则保留失败或结果不确定的尝试。

所有提案都先成为**候选项**，只有宿主/操作者显式审阅才能激活。精确引文只建立
来源关联，不证明提议的值能从引文推出。接受前应审阅值及其来源；模型仍可能提出
错误陈述或敏感值。这不是通用的机密检测器，也不是事实真伪验证器。

槽位按精确的 `(kind,key)` 标识。已有值占据该槽位时，第二个候选项必须显式提供
`replace:true` 才能激活；替换会将旧版本保留为 superseded。系统不会自动对
`language`、`reply.language` 和 `preferred_language` 做语义去重。请检查这些提案
并拒绝不恰当的别名，不要假设模型选择的 key 构成规范本体。编辑激活值会创建一个
新的激活版本，关联前一版本和操作者备注。原始来源引文继续说明早先提案的来源，
不能作为这次编辑正确的证明。

<a id="api-and-cli"></a>
## API 与 CLI

以下 HTTP 路由都位于 `/api` 下，沿用已有 bearer 认证。JSON 请求拒绝未知的身份/
授权字段。所有修改都必须提供精确的当前 `expected_revision`；冲突后需要检查状态，
不能强制覆盖或让模型静默重试。

| 操作 | API | CLI |
|---|---|---|
| 导出记录、版本、来源及审计哈希 | `GET /memory` | `memory` |
| 有界召回 | `POST /memory/recall`，请求为 `{"text":"project runtime"}` | `memory-recall "project runtime"` |
| 显式调用模型提取 | `POST /memory/extract` | `memory-extract extract.json` |
| 接受/拒绝候选项 | `POST /memory/review` | `memory-review review.json` |
| 编辑激活值 | `POST /memory/edit` | `memory-edit edit.json` |
| 遗忘一个槽位及其全部版本 | `POST /memory/forget` | `memory-forget forget.json` |
| 使用冻结召回结果开始一个轮次 | `POST /sessions/{id}/memory-turns` | SDK/API |

示例请求文件如下，配合 `taskloom --config local-provider.json COMMAND` 使用：

```json
{"expected_revision":0,"session_id":"source","turn_id":"one","request_id":"learn-source"}
```

```json
{"expected_revision":1,"id":"actual-candidate-hash","accept":true,"replace":false,"note":"checked against the user's source statement"}
```

```json
{"expected_revision":2,"id":"actual-active-hash","value":"Chinese","note":"owner clarified the preference"}
```

```json
{"expected_revision":3,"kind":"preference","key":"language"}
```

目标 session 仍通过 `POST /sessions` 创建。其 `memory-turns` 请求体使用普通的
`{turn_id,prompt}` 结构。普通 `turns` 仍不包含记忆。使用记忆的路由会将查询、
命名空间、revision 以及关联来源的命中记录冻结到明确标记为 **User-data** 的 JSON
封装中，并将原始 `request` 单独保存。它不改变系统前缀，也不改变工具/授权。
类似提示的记忆内容不能授予工具权限。封装可在归档 transcript 和持久化输入中查看；
客户端可将其 `request` 单独展示。再次进入相同轮次时，即使记忆已经变化，也会复用
该封装。原始请求或 scope 不同会被拒绝。

召回使用现有 Unicode tokenizer 计算本地词法重叠。显式审阅过的偏好即使没有词语
重叠也可以被召回；如果只允许严格按查询匹配，可关闭这一选项。候选、已拒绝和已
替代记录都被排除。条目数和序列化字节数受限；放不下的高排名记录会被报告，后面
较低排名且能放下的记录仍可能返回。请查看 `matched_terms`、`preference`、
`omitted` 和 `skipped_oversize`。这不是 embedding 索引，也不保证跨语言或改写后
仍能语义召回。

CLI 的导出、召回、审阅、编辑和遗忘操作不加载生成模型或 MCP 凭据。CLI 提取只加载
配置的生成模型，不连接配置的 MCP 服务，也不提供工具。SDK 用法如下：

```rust,no_run
use taskloom::runtime::memory::*;
# async fn example() -> Result<(),taskloom::runtime::RuntimeError> {
let store = FileMemoryStore::new("state/memory");
let access = MemoryAccess::reader(MemoryScope {
    tenant:"local".into(), project:"assistant".into(), owner:"alice".into()
}, "authenticated-actor")?;
let manager = MemoryManager::new(&store);
let recalled = manager.recall(&access, "project runtime", &MemoryRecallPolicy::default()).await?;
// Pass a curator access object for review/edit/forget; never derive it from
// the model's answer. Extraction uses an explicitly bounded AgentLoop/RunStore.
println!("{} source-linked memories", recalled.hits.len());
# Ok(()) }
```

<a id="recovery-erasure-and-migration"></a>
## 恢复、擦除与迁移

版本 1 的文件快照位于 `state_dir/memory/<scope-hash>.memory.json`。写入取得每个
scope 的操作系统锁，验证 CAS/审计前缀，flush 临时文件，然后原子替换旧快照。
读取时发现损坏会失败，不会静默重置状态。上限为 16 MiB、4096 条记录、16,384 个
被遗忘的来源绑定和 20,000 个审计事件。准入还会为每条保留记录预留 2 KiB、一个
可能的 tombstone 和一个可能的擦除事件，避免已准入的快照满额后无法执行管理性
遗忘。达到上限会拒绝操作，不会替换有效快照。计划迁移前请导出/备份；实现其他
`MemoryStore` 时应保留 scope 和 revision。

提取 request ID 将 scope 和选定的精确输入绑定到持久化 `memory-<hash>` 子运行。
请求已经完成时，用新检查过的记忆 revision 重复该请求会复用其答案，不再调用模型。
如果生成完成后记忆 CAS 或容量检查失败，已完成的提取运行仍保留在 run store；
请检查它，并用正确 revision/配置重试**同一个 request ID**，不要静默生成新的付费
请求。中断生成会保留支出不确定性；正常的中断模型恢复可在原上限内准入下一次尝试。
即使提取调用方丢弃其 future，API 准入名额仍会释放。

遗忘会从记忆快照中物理删除该槽位的全部候选/当前/已替代/已拒绝版本。只保留审计
记录哈希和来源绑定 tombstone，防止旧提取结果以相同来源/槽位重新激活该值，即使
后来的提取器换了措辞也不允许。真正新的用户陈述可以再次提出该槽位。这是记忆
存储中的擦除，不是安全擦盘，也不会删除来源 session、已完成提取运行、已经冻结的
轮次输入、导出或外部备份。这些历史分别遵循自己的保留策略。新召回排除已遗忘
记录，旧的冻结输入仍可复现。

升级不会自动导入旧历史或转换 schema。缺少 `memory` 时，保留应用此前行为、
session 格式和持久化配置指纹。直接构造 `AppConfig` 结构体字面量时，需要增加这个
可选字段，或使用 `..Default::default()`。

<a id="reproducible-acceptance"></a>
## 可复现验收

```powershell
cargo test --locked --all-features --test agent_memory --test app_memory
python examples/benchmarks/native_memory.py target/native-memory-new --config local-provider.json --taskloom target/debug/taskloom.exe
```

测试明确标记模型 fixture，覆盖 CAS/隔离、来源检查、有界 Unicode/负向召回、
权限注入、CRUD/重启、冻结输入、防止已遗忘值复活、模型支出不确定性，以及无需
凭据的 CLI 管理。原生示例仅调用明确标为零价格的 loopback API，原样保留模型提案，
只整理预先标注且有来源支持的值，并测试真实新 session 使用、冲突、CLI 编辑、
宿主重启及擦除。`acceptance/p1-memory-20261128.json` 记录结果和局限；这个公开的
小样本不是广泛的提取质量基准。
