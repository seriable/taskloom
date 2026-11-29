# __TASKLOOM_TEMPLATE__ Agent 入门项目

这个项目实际使用 Taskloom 的持久运行、工具权限、审批和引用校验。默认模型是确定性的离线 fixture，用来验证接入流程，不代表真实模型效果。

依赖通过创建时显式选择的本地 Taskloom 源码路径加载。保留生成的 Cargo.lock，并在更新依赖后单独验收；没有依赖尚未发布的 crates.io 版本。

## 运行

在生成的项目目录执行：

```sh
cargo run -- import handbook Handbook knowledge/handbook.md
cargo run -- start demo "approval recovery"
cargo run -- inspect demo
cargo run -- trace demo
cargo run -- replay demo
```

`research` 和 `knowledge` 模板会调用真实本地检索工具并生成 CitedReport；`cargo run -- verify demo` 会对照当次归档的工具证据检查精确引文和来源。它不证明观点得到语义支撑。`knowledge` 项目还可以直接 `cargo run -- search "approval"`，不调用模型。

`approval` 模板把业务请求写入固定的 `.taskloom/requests/`，不会发送支付、邮件或其他外部请求。`start` 必须先停在 waiting_approval；查看 `pending_approval` 的工具、参数、权限和 request_id，审阅后明确运行：

```sh
cargo run -- approve demo EXACT_REQUEST_ID operator "reviewed exact summary and destination"
cargo run -- resume demo
```

拒绝可用 `reject` 代替 `approve`。审批决定和恢复是独立步骤，可在不同进程中执行。再次 `resume` 已完成的运行不会重复写入。新的任务请用新 ID。不要手工修改运行 JSON，也不要删除不确定记录来重试非幂等副作用。

写工具定义还绑定 `.taskloom/requests` 的绝对目标路径 SHA-256；目录尚未创建或创建后的同目录重启保持同一身份。把已批准的 `.taskloom` 状态复制到另一项目目录后，`resume` 会因目标身份变化拒绝写入；迁移到新目录需创建新运行并重新审批。这是目标路径身份绑定，不是对宿主目录或符号链接替换的文件系统隔离。

`business` 模板把这些步骤串成同一个持久 run：导入资料→`knowledge_search`→带原文引用的报告→审阅完整报告参数的精确审批→固定目录业务文件。获批后，写工具在落盘前读取**该 run 已执行的检索结果**校验引用，未检索或伪造来源会拒绝；它不以现在语料中的任意文本代替当次证据。模型包装器还要求写入成功后的最终JSON严格等于已批准、已确认的报告，否则运行失败并保留已知写入，不自动再写。`verify demo`核对报告与证据；缺少证据或拒绝审批不会写文件。这些校验不证明观点得到语义支撑，仍需独立判断。

业务模板未确认写入时直接返回引用报告也会拒绝完成；单纯问答请选knowledge/research模板。写入前引用校验发生在获批后的工具执行阶段，审批仍需人审完整参数，不能把机器精确引文检查当作语义或业务正确性审查。

## 调试与回放

`inspect` 提供完整本地状态，包括 prompt/工具输入输出；请当作私有数据保存。`trace` 从已验证日志投影模型、工具、审批和失败阶段；没有网络上传。`replay` 按保存顺序播放历史消息和事件，明确报告模型和工具派发均为 0；这是只读历史回放，不是重新执行程序，也不会重试副作用。

这些冷读取命令不需要 provider 配置或密钥。检索无结果、权限错误、预算不足等会返回失败退出码，并保留运行状态供定位。遇到 `needs_recovery` 时，使用宿主的显式 reconcile 流程核对真实结果；本项目不自动清除未知效果。

## 使用真实模型

复制 `live.example.json` 为 `live.json`，填写实际模型、受审阅账号 namespace、API 地址、密钥环境变量名、实际单价和费用上限。密钥只放在本地环境变量中。占位模型和全零占位价格不能用于启动付费模式；订阅计次额度需要独立核算策略，不能虚构 token 单价。

```sh
cargo run -- --config live.json start live-demo "approval recovery"
cargo run -- trace live-demo
```

真实模式通过 OpenAI-compatible gateway 预留预算并记账；不会自动切换模型。更改配置后请使用新 run ID；旧运行恢复会校验冻结配置。这里的 `research` 是本地资料研究示例，联网研究必须额外配置宿主授权的 Web 工具；不会自行抓取任意 URL。

## 录制边界并受控重执行

以下和 `replay ID` 的历史播放不同：录制真实 Model/Tool 输入与结果，再通过 durable 状态机重新执行边界控制；重执行没有真实模型和工具 callback，写类型工具仍需新 run 的精确审批。

```sh
cargo run -- record recorded "approval recovery" .taskloom/sample.cassette.json
# approval 模板先用普通 approve 审阅 recorded 的 ticket，再运行：
cargo run -- record-resume recorded .taskloom/sample.cassette.json
cargo run -- cassette-inspect .taskloom/sample.cassette.json
cargo run -- cassette-replay .taskloom/sample.cassette.json replay-1
# approval 模板在此等待新的 ticket；旧 ticket 无效：
cargo run -- cassette-approve .taskloom/sample.cassette.json replay-1 NEW_TICKET operator "reviewed simulated operation"
cargo run -- cassette-resume .taskloom/sample.cassette.json replay-1
```

research/knowledge 通常在 record 后直接完成并 seal，不需要再次 record-resume 或审批。审批后的原运行继续录制必须用 record-resume；普通 resume 不会补录，缺少边界不能 seal。

源码或程序重新构建后，源身份可能变化，旧 cassette 重执行会拒绝；请显式创建新分支，而不是忽略分歧：

```sh
cargo run -- cassette-branch .taskloom/sample.cassette.json branch-1 "recovery"
cargo run -- record-resume branch-1 .taskloom/branch.cassette.json
# approval 模板仍需审阅 branch-1 的新 ticket，再 record-resume。
cargo run -- cassette-diff .taskloom/sample.cassette.json .taskloom/branch.cassette.json
```

新分支只保存新输入、使用当前宿主合同；没有复制旧授权、工具结果或审批，创建时不派发。私有 lineage 回执保存到 `.taskloom/branches/`，与 run 创建不是同一事务；失败后请检查文件和运行现状。cassette 文件可包含原文、工具输出、审批记录及模型私有状态，请保存在 `.taskloom/`，不要公开上传。摘要/差异仅输出 hash 和数量。Pending、失败、未知用量/效果以及未完成录制都拒绝继续、重执行和分支，没有 live fallback 或自动重试。
