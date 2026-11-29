# 固定来源授权的显式迁移与撤销

`sources-sync`/`sources-watch`仍只读取启动时由宿主冻结的确切文件清单。
清单改变不会自动获得新权限。新增`source_sync_status`和
`migrate_source_authorization` SDK及对应冷CLI，提供同dataset的显式替换入口：

```console
taskloom --config app.json sources-status
taskloom --config app.json sources-migrate private-reviewed-plan.json
```

两个入口都不创建Application，不初始化模型、MCP、embedding或遥测客户端。
status不取得续租锁，也不读取授权源文件；SQL后端仍要连接宿主指定数据库读取
schema/dataset/状态。status只返回journal/corpus指纹、revision、数量和完成情况，
不回显路径、文档内容、旧清单或审阅说明。

## 计划绑定与执行

PLAN是私有JSON，含以下精确字段；旧清单须由宿主保留，不能从资料正文生成：

```json
{
  "version":1,
  "expected_journal_binding":"来自sources-status的journal_binding",
  "expected_corpus_revision":1,
  "previous_manifest":{
    "version":1,"update_index":false,
    "sources":[{"id":"handbook","title":"团队手册","path":"E:/approved/handbook.md","delete_when_missing":false}]
  },
  "new_manifest":{"version":1,"update_index":false,"sources":[]},
  "retain_revoked_documents":true,
  "note":"已审阅撤销最后一个文件来源；保留现有知识文档作为手动导入资料"
}
```

迁移要求精确旧journal、旧manifest及当前dataset绑定，核对所见corpus revision。
新增/保留ID必须尚未被其他资料占用，或仍精确匹配原owned文档hash。改标题、
改同一ID的固定路径、增删来源都需要这份新计划，不能借新清单覆盖他人或手改资料。
清单允许0..64项，因而可以显式撤销最后一个来源。

执行同时持有source和index的既有短文件锁或SQL续租guard；SQL保存journal在同一
事务锁定并重验两份owner/epoch，index失权不能只凭source仍有效而提交。未完成source计划
必须先按原清单处理；index有pending/unknown付费结果也会拒绝授权迁移。
本入口不重试模型、不清费用、不修改corpus/index/spend或pgvector发布记录，
不读取新路径，也不自动启动下一次同步。新路径是否可读、是否实际落在原始
确切授权句柄上，仍由之后显式sources-sync检查。

这不是corpus/index跨对象事务：corpus revision是迁移观察时核对的快照。
另一进程之后修改corpus，原owned hash仍受保留，下次同步会拒绝覆盖该变更。
迁移本身没有corpus写操作。普通运行的工具/审批绑定和读取权限也不因迁移被扩大。

## 撤销与恢复

`retain_revoked_documents=true`是必需确认。撤销的是**后续源文件同步授权**，
已有文档转为不再owned的手动资料，检索可见性保持。这不等于删除知识或撤销
RAG读取权。若要删除已有知识，另行通过宿主的显式删除/CAS及索引更新流程处理，
不可把撤销来源当作隐式数据删除。

旧watch下一轮发现binding改变即停止，不再按旧清单打开文件；已经取得source
guard的同步与迁移不能并行提交。新清单要由宿主明确重新启动watch。
重新加入已转为手动资料的同名ID会拒绝采用，不能借重新授权抹掉手改内容。

授权替换在同一个journal中原子保存：追加from/to binding、原journal/corpus/
计划指纹、说明hash及被撤销ID的hash。审计最多64次，满后拒绝，不截断旧记录；
需保留完整历史后由宿主明确创建新dataset和对应授权，不提供静默清零入口。
完整原清单、审阅说明和迁移计划由宿主在私有位置保留。

如果保存确认丢失，先sources-status核对当前binding和审计数量。旧计划即使
重复执行也会因journal改变而拒绝；不把失败当作尚未保存，不自动回退或重复迁移。
原v1 journal无须隐式迁移；只有本显式操作升级为v2授权审计格式。
旧代码会拒绝v2，不能仅删审计字段或调低版本来回退。停机回退应保留新增审计、
未知费用及完整匹配的状态备份，并遵守[来源/索引合同](app-source-sync.md)。

```console
cargo test --locked --features app --test source_authorization -- --test-threads=1
cargo test --locked --all-features --test app_retrieval -- --test-threads=1
```

测试分别覆盖真实分进程冷CLI、撤销最后来源、保留数据、旧watch失权、未创建新
文件不读、旧/跨dataset计划拒绝、pending不清、审计64项上限、unknown embedding
费用不重复派发，以及legacy索引→generation→完整备份回退的跨进程控制。
真实云、Kubernetes及多机文件系统行为仍单列，不从这些本地控制推导。
