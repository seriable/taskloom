# 业务拒绝场景的真实模型回归

**中文** | [English](rust-known-regression.en.md) | [原始评测](rust-four-area-evaluation.md)

原冻结 v2 四框架各 7/8 的结果不变。失败的 80 元工单场景要求保留 `pending`，
但旧输入只提供题目，没有给出初始状态；`read_evidence` 也没有枚举允许读取的
文档 ID。Taskloom 的旧实际回答先请求了非授权文档，随后正确拒绝费用，却把状态
报告成 `null`。实际业务写入为 0。不能改评分标签来把原记录变成通过。

新增独立 v3/v4 目录与 profile，不改旧 v2 的 18 个封存输入、标签或回执：

| 已知场景版本 | 实际改动 | 本次 Windows 结果 |
| --- | --- | --- |
| v3 | 提供初始工单事实、允许的文档 ID，收窄读取 schema，使用原生最终 JSON 校验 | 开发 fixture 4/4；真实 Qwen 7/8，状态仍为 null 被校验拒绝；17 次模型调用 |
| v4 | 再提供完整输出结构和通用状态语义：报告执行后的当前状态，未更新则保持初始状态 | 开发 fixture 4/4；真实 Qwen 8/8；17 次模型调用 |

v4 的真实业务结果：40 元工单执行恰好一次预授权本机更新，80 元工单拒绝且维持
`pending`；全部真实模型题共 1 次业务写入、0 次权限拒绝、0 次未知 HTTP 用量。
这不是实际报销系统的云端接入验收。两次真实回归合计 34 次订阅内调用。

模型固定 `qwen3.8-max`、原阿里云订阅端点、温度 0、关闭 thinking。每题仍最多
8 次模型请求、8 次工具、512 输出 tokens、120 秒；每 campaign 明确不超过 64 次。
只传任务事实和结构要求，不传 `truth`、fixture 脚本、引用答案或语料正文。
原生 JSON policy 的 `max_repairs:0`：本轮未配置可核实的货币价格/支出上限，
因此不启用需要明确 model-spend cap 的付费修复。未知原生预算仍原样保留，
不能用 HTTP token 用量已知来推断货币费用已知或退款。

v4 profile 外部核对 pin：

```text
db5eba8faebc98c26d6b85bd9a7d3a6758cea5c6723e1da980e260a3619df287
```

```powershell
python tests/rust_four_area_v3.py
python tests/rust_four_area_v4.py
python examples/benchmarks/rust_four_area/v4/run.py `
  --output D:/reviewed/new-v4-run --source-root D:/reviewed/upstreams `
  --build-root D:/reviewed/build --frameworks taskloom --split test `
  --profile examples/benchmarks/rust_four_area/v4/profile-v4.json `
  --profile-sha256 db5eba8faebc98c26d6b85bd9a7d3a6758cea5c6723e1da980e260a3619df287
```

上例默认为 fixture。真实请求还需 `--mode live --live-config CONFIG.json
--subscription-only --disable-thinking --max-live-requests 64`，并在运行前由宿主
配置密钥环境变量。不得将密钥写入命令参数或公开回执。

所有失败（包括开发期未配置修复预算而派发前拒绝的 fixture）、中间 v3 7/8 和
最终 v4 源码/二进制/HTTP 观察身份分别保留在[独立回执](acceptance/rust-known-regression-20261129.json)。
v4 是看过失败之后修订任务契约的 **已知问题回归**，没有新的未见测试集或独立
人工评分；其他框架没有按 v4 再测，不能把 8/8 与旧 7/8 做排名。
