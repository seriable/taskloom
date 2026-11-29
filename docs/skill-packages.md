[中文](skill-packages.md) | [English](skill-packages.en.md)

<a id="data-only-skills-templates-and-connectors"></a>
# 纯数据技能包、模板与连接器

`runtime` SDK 和可选 `app` 宿主支持可安装、按内容固定身份的技能包。包内包含
UTF-8 指引、类型化角色/输出合同、工作流模板及连接器配置示例。安装只存储静态
JSON 对象，不执行脚本、注册工具、启动服务、读取声明的凭据或授予权限。

<a id="package-format-and-authoring"></a>
## 包格式与编写

示例位于 `examples/skills/`：

| 包 | 用途 |
|---|---|
| `evidence-base` | 可复用的证据与权限指引依赖 |
| `research-brief` | 本地语料研究角色，以及带引用的来源摘要模板 |
| `connector-notes` | 仓库元数据、笔记状态和经过审批的追加笔记模板 |

每个目录根部都有 `skill.json`。格式 1 声明名称、精确版本、描述、每个资源的
SHA-256、精确依赖 `{name,version,digest}` pin、工具 effect/权限、所需凭据的
**名称**、角色、模板，以及可选的连接器示例元数据。名称使用小写 ASCII 字母、数字
和连字符；版本是精确、规范的 `major.minor.patch` 整数三元组。此格式不支持版本
范围、预发布版本、网络 URL、安装钩子或隐式下载依赖。

资源路径必须是可移植的相对路径。角色选择一个指令资源、显式固定的直接依赖中的
可选资源、声明的工具名，以及一个 `WorkflowOutput` 合同。模板的 DAG/PEER 规范
引用包内角色；宿主用自己的前缀挂载它们。模板输入在持久化工作流或派发模型之前
通过 schema 验证。内容包含操作不会展开文本内部出现的指令。连接器 JSON 是文档，
不会自动应用到宿主配置。

从可信编写源创建确定性的普通 POSIX USTAR 归档：

```powershell
python examples/skills/pack.py examples/skills/evidence-base target/evidence-base.tar
python examples/skills/pack.py examples/skills/research-brief target/research-brief.tar
python examples/skills/pack.py examples/skills/connector-notes target/connector-notes.tar
```

辅助工具只创建新归档，并检查声明的资源哈希。请保留 LF 内容；仓库属性将这些源码
文件在 Windows 上也固定为 LF。有意修改资源后，应更新 manifest 哈希并发布新版本。
更新依赖需要其新的精确 pin。随附研究示例中的依赖 pin 与随附 evidence-base 包一致。

Rust 读取器独立限制传输大小为 8 MiB、最多 128 个资源/256 个条目、每条目最多
256 KiB、总内容 4 MiB、manifest 128 KiB。它只接受未压缩 USTAR 普通文件/目录，
拒绝链接、设备、GNU/PAX 扩展、gzip/zip、路径穿越、绝对路径/盘符路径/流路径、
Windows 保留名、大小写冲突、无效校验和、非零填充、重复条目和有歧义的尾随字节。
资源转换为内存字符串和单个按摘要寻址的 JSON 对象；不会将任何归档路径解压到磁盘。
合并后的角色指引最多为 128 KiB。依赖解析最多处理 32 个包/16 MiB，并有深度限制。

包摘要是格式 1 规范化后的 manifest/资源身份，不是 tar 字节哈希，也不是发布者签名。
格式和默认序列化形式会被规范化；全部声明内容和依赖都会绑定到该身份。授予包访问
权限前，请审阅来源及内容。哈希证明身份与完整性，不能建立发布者信任，也不能证明
事实质量。

<a id="install-inspect-and-retire"></a>
## 安装、检查与退役

```powershell
taskloom --config host.json skills
taskloom --config host.json skill-install target/evidence-base.tar 0
taskloom --config host.json skill-install target/research-brief.tar 1
taskloom --config host.json skill-install target/connector-notes.tar 2
```

最后一个参数是精确的当前 catalog revision。应先安装依赖。输出包含精确的
`package` pin 和 `activated:false`。这些命令不初始化模型/MCP 服务，也不加载其
凭据。要检查或退役，将单独的 `{name,version,digest}` 对象写入 `pin.json`：

```powershell
taskloom --config host.json skill-inspect pin.json
taskloom --config host.json skill-retire pin.json 3
```

catalog/对象写入使用 catalog 操作系统锁、CAS、flush 后的原子替换，以及
`state_dir/skills` 下的不可变内容对象。同版本但不同内容的安装会被拒绝，即使这个
版本已经退役。检查当前 revision 后，相同内容的重复安装是幂等的。对象写入中断
不会让包进入激活状态；应使用相同归档和当前 catalog revision 重试。catalog/对象
损坏时直接失败，不会静默重置。上限为 256 个已知版本和 20,000 个审计事件，并
为退役事件保留余量。请保持该目录可信，备份时将 catalog 与对象一起备份。

退役会将包从新的激活/选择中移除。必须先退役已安装的依赖方，不会隐式级联操作。
对象仍保留，供审计和显式恢复 pin 使用。已经加载的应用保留自己的冻结快照；要
改变准入，应停止、重新配置并重启它。退役不等于终止运行进程，也不会删除旧运行
历史。

<a id="host-activation-and-durable-identity"></a>
## 宿主激活与持久化身份

宿主配置另行显式启用技能包，并使用已验证的安装 pin：

```json
{
  "skills": [{
    "package": {"name":"research-brief", "version":"1.0.0", "digest":"COPY_THE_EXACT_INSTALLED_DIGEST"},
    "mount": "research",
    "mode": "active",
    "grant": {"tools":["knowledge_search"], "permissions":["knowledge:read"], "credentials":[]}
  }]
}
```

这只是配置片段，不是完整的模型服务配置。研究宿主必须启用知识访问，并为输出修复
设定明确的生成上限。挂载前缀为 1–14 个小写 ASCII 字母/数字/连字符；挂载后的角色
名不能与宿主角色或其他挂载冲突。

每个依赖的工具要求必须匹配宿主实际注册的工具 effect 和完整权限集合。grant
必须是原宿主策略的子集。所需凭据名既需要包的显式 grant，也需要宿主配置对应的
provider/service 名称；包文本永远不会收到环境变量值。包不能将写操作降格为读取、
为宿主定义服务端点、扩大工具策略、免除精确审批、移除支出上限，或静默重试不确定
的 effect。工具服务和 embedding 费用仍遵循宿主各自独立的边界。

新的持久化技能子运行在 `RunConfig.skill_binding` 中冻结根包、传递依赖 pin、本地
角色和 grant 身份，同时冻结已有的精确工具定义、限制和审批策略。工作流任务合同
也冻结指引和输出 schema。变更包/版本/内容/依赖或 grant，不能批准或恢复旧操作。
请保留旧操作的原始 pin/配置。审批与恢复仍需要原合同；删除工具或改变其定义不能
凭空产生重放它的权限。

原包被显式退役后，`mode:"recovery_only"` 允许宿主恢复其精确合同。应用会隐藏它的
模板，并拒绝使用这些角色创建新工作流，但允许旧工作流恢复。请使用单独的恢复
配置，不要静默替换成新版本。SDK 在 `ActivatedSkill` 上暴露 mode；SDK 宿主使用
底层 `configure_role` builder 时，必须自行执行开始/恢复准入控制。宿主的身份
认证与授权仍由调用方负责。

`GET /api/templates` 列出激活的模板；`GET /api/roles` 包含编译后的角色合同。
`POST /api/templates/{mount}/{template}/runs` 只接受 `{id,input,limits}`，并创建
普通的持久化工作流。它不接受调用方提供的 grant、角色实现或包。请使用已有的
workflow/node 路由检查、批准、暂停/恢复和核对它的状态。

<a id="working-mcp-connector-source"></a>
## 可运行的 MCP 连接器源码

`connector_service.py` 是需要显式启动、仅监听 loopback 的 MCP HTTP 服务：

```powershell
python examples/skills/connector_service.py --notes target/example-notes --repository seriable/taskloom
```

先在进程环境中配置 `TASKLOOM_EXAMPLE_CONNECTOR_TOKEN`，至少十六个字符，无需
将其值发到聊天。连接器示例 JSON 展示了显式宿主端点、命名空间、token 环境变量
以及三个 binding。激活 connector-notes 时需授予该凭据名。安装不会启动服务。
运行模板需要能调用工具的模型；离线演示不能替代原生执行证据。

仓库身份是服务器启动参数，不是模型输入。元数据使用一次有界 HTTPS 请求访问公开
`api.github.com`，不使用环境代理、不跟随重定向、不自动重试，并限制每个进程最多
二十次请求。私有访问需要另外指定 `--github-token-env`，不会自动发现环境中的
凭据。示例为公开 REST 读取明确设置零 API 价格；速率/响应/失败观察与模型费用
分别保留。该服务是有界示例，不是生产级 GitHub 集成。

笔记使用专属目录、有界的精确文本以及 flush 后的追加写入。工具明确为**非幂等**；
JSON-RPC ID 不会对写入去重。可选 `--fail-after-append-once` 会持久化一条笔记后
丢失响应，用来演练核对。操作者记录观察结果前，应检查 `notes_status` 和外部记录。
绝不能将响应丢失转换成自动重试追加。原生 harness 显式执行这些操作者动作，并将其
与模型生成分开标记。仓库/存储身份参与工具描述，因此改变它们会改变冻结的工具合同。

<a id="migration-and-acceptance"></a>
## 迁移与验收

升级不会自动导入或激活包。空 `skills` 和缺失 `skill_binding` 在序列化时不增加
新字段，从而保留原配置指纹。直接构造 `AppConfig`/`RunConfig` 字面量时，需要增加
新字段或使用适当的默认值更新。类型化任务 API、默认 feature、依赖集合和
Rust 1.86 要求保持不变。包是指引数据，不安装 Rust/Python 依赖，也不会为普通
宿主工具提供沙箱。后续包格式变更必须保留格式 1 的摘要语义，或使用新格式；不能
静默改写旧身份。

```powershell
cargo test --locked --all-features --test agent_skills --test app_skills
python examples/benchmarks/native_skills.py target/native-skills-new --config local-provider.json --taskloom target/debug/taskloom.exe
```

自动测试使用明确标记的模型 fixture，覆盖控制、权限、归档以及审批/重启行为。
原生验收实际在没有模型凭据的情况下安装示例归档，启动 MCP 服务，调用配置的
零价格本地模型，读取实时 GitHub 数据，向文件系统追加内容，并跨宿主重启和包退役
核对一次真实丢失的响应。带引用研究模板的模型失败保留原样；包安装成功或连接器
用例通过，都不能证明通用研究质量。transcript、失败、价格、检查及源码/产物身份
见 `acceptance/p1-skills-20261128.json`。P0-P2 尚未完成。

显式的新源码版本 `examples/skills/research-located` 发布了 **research-brief 1.1.0**
manifest，使用 `located_cited_report`，依赖未修改的 evidence-base 1.0.0。第一次
原生探测仍因文档身份错误、缺少序号标记以及引文带来源前缀而失败，宿主拒绝了这些
输出。第二次探测澄清角色指引，并提供 JSON 格式的定位反馈，四个模板和十三项控制
检查全部通过。研究答案引用了实际审批文档，原始序号格式的模型 JSON 与宿主的显式
映射一起保留。提示、包摘要和输出格式发生了变化；这是新一轮验收，不能作为与
1.0.0 在受控条件下相比的得分提升。

```powershell
python examples/benchmarks/native_skills.py target/native-skills-located --config local-provider.json --taskloom target/debug/taskloom.exe --research-package research-located
```

1.0.0 的源码和失败证据保持不变。只有新运行才选择 1.1.0；任何旧运行恢复都应保留
原包和配置。声明的有界源码示例现已有原生执行证据；通用研究质量、更大规模协作、
注册表信任及多用户授权仍是各自独立的门槛。精确条件和保留失败见 `final-output.md`
和 `acceptance/p0-locators-20261128.json`。
