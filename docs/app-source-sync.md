# 固定资料同步与 App 索引代际

新增 `retrieval.incremental_index`、`live_index` 默认 false，默认 JSON 省略，
保留原 legacy index 格式。启用是宿主操作；模型文本、安装 skill 或远端 HTTP
请求都不能选择本机源文件路径。

## 索引与迁移

先导入资料、配置真实 embedding 服务/币种/单价/每次预留和总费用上限。
`index-status` 返回 `corpus_revision`、`configuration_binding`。

```sh
taskloom --config app.json index-build REV RETRIEVAL_BINDING
# 已有 legacy index 精确匹配完整当前 corpus 时，可改用零模型迁移：
taskloom --config app.json index-migrate-generation REV RETRIEVAL_BINDING
taskloom --config app.json index-update REV RETRIEVAL_BINDING
```

构建与迁移二选一；迁移要求显式 `incremental_index=true`，核对完整 snapshot
hash、model identity、document context，不加载模型凭据、不猜测历史快照。
迁移前保留同一个备份点的 corpus/index/spend/config。已采用 generation 后
拒绝静默降回 legacy；回退必须停服务、恢复完整匹配备份，不能只恢复旧 index
或丢弃未知费用及审计。

更新只嵌入变化 chunks，精确复用不变 chunks；删除清除向量，全部删除发布
None tombstone并保留向量空间合同，随后恢复资料仍核对model/维度/context。
清空和空语料查询不发送 embedding 请求。index 和捕获的 snapshot 在同一对象
原子发布；**corpus 本身是另一对象，没有跨对象事务**。构建结束与查询时均
核对完整 snapshot；并发变更会拒绝读取，不混用旧向量和新正文。

## 固定来源与有限自动同步

宿主提供私有清单，每项必须为确切绝对路径、UTF-8 regular file，不递归扫描、
不解析 URL 或执行内容。路径需替换成本机真实文件：

```json
{"version":1,"update_index":true,"sources":[{
  "id":"synced-handbook","title":"团队手册",
  "path":"E:/approved-documents/handbook.md","delete_when_missing":true
}]}
```

```sh
taskloom --config app.json sources-sync private-sources.json
# 清单启动时读取一次；60轮，每5000ms同步；任何错误立即停止。
taskloom --config app.json sources-watch private-sources.json 60 5000
```

最多64个固定来源、单文件8MiB；空清单可用于显式撤销全部来源后的停止状态。
一次先读完并验证全部来源，再持久化不可变计划。
每一步用 revision CAS，记录完整语料 before/after hash。中断仅续完原计划；
已提交但 cursor 未确认时，精确 after hash允许推进，不重复 replace。源文件
后来变化留给下一次同步。

只创建原本不存在的 ID，并记录完整 Document hash。更新/删除只作用于仍匹配
该 hash 的 owned ID。别人导入的同名 ID、手工修改、并发变更均拒绝覆盖。
缺失文件必须显式 `delete_when_missing=true` 才可删除自己拥有的资料。
清单变化需停同步、保留journal，并用[明确绑定的授权迁移计划](source-authorization.md)
替换清单；撤销保留既有资料转manual。dataset改变或未决冲突仍拒绝，不自动rebase、
抢占来源或清除失败。这里是应用授权边界，不是针对能操纵宿主文件系统的
攻击者的 OS 文件沙箱。

内容读取前核对**已打开句柄**的最终路径与原始绝对授权路径，并从同一句柄
有界读取，不再按路径重开文件。Windows使用GetFinalPathNameByHandleW，Linux
使用/proc/self/fd；不可核对时拒绝。Linux需可读procfs，其他OS当前不支持该
同步入口。文件读取期间size/mtime变化会拒绝采用；这不把来源文字升级为可信指令。

`update_index=true` 明确允许使用既有持久 embedding 预算更新，必须先有
generation；首次构建仍为显式操作。同步语料和嵌入各自落日志，嵌入失败时
资料可能已更新；查询拒绝陈旧索引，不以资料成功冒充整个流程成功。

## 查询生效与未知结果

默认 reader 冻结 index，需要重启采用新代际。显式
`mode="hybrid", incremental_index=true, live_index=true` 后，本地 reader
每次查询加载并验证当前generation，不重启、不在查询时同步或构建。
该策略改变冻结工具身份，旧 run不能直接在新策略下恢复。live 目前只支持
本地generation；pgvector/Qdrant仍为显式发布。

可能付费的更新在费用预留/RPC之前保存pending intent。超时、取消、崩溃后
watch/update/full build拒绝重复发送；未知费用保留。核对供应商结果后，如果
明确不采用该次结果，可使用精确intent hash和有界说明：

```sh
taskloom --config app.json index-update-abandon REV INTENT_BINDING "reviewed unknown attempt; not adopting its result"
```

此操作不退款、不调用模型，追加审计；新尝试仍需显式操作。审计最多64条，满后
拒绝并要求保留原记录后迁移。SQL build在认证刷新后、实际embedding send最后
本地边界再检查owner/epoch；远端已收到的请求不能靠本地租约撤销。

```sh
cargo test --locked --all-features --test app_retrieval -- --test-threads=1
cargo test --locked --all-features --lib retrieval::sources -- --test-threads=1
```

这些本地控制验证状态和收费边界，使用真实HTTP/文件系统与确定向量fixture；
不代替真实embedding质量、独立人工或生产长期稳定性验收。
