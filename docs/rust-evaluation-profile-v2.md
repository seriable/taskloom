# 评测 profile v2 的事前封存

本版本补足了 v1 只冻结数据、事后记录控制器 hash 的缺口。dev 与 test 共用 `examples/benchmarks/rust_four_area/profile-v2.json`，在源码快照、构建、真实模型凭据读取之前验证，并在每次模型/工具派发前复查。旧 v1 fixture/live 结果继续按各自旧合同解释，不能追认为已经通过 v2 事前封存。

调用者必须从独立审核的运行配置、发布记录或固定命令传入期望 SHA。当前审核值是：

```text
b0ae71878f47934ac13ae31011fbe30f1918d50b7dc3165dee7d90c2d9e83856
```

验证入口不会从待验证文件、相邻 `.sha256` 文件自动取得“期望值”。用 `--profile-sha256 (Get-FileHash 待验证文件).Hash` 会失去外部信任依据，应禁止这种调用方式。检查文件的实际 hash 可以用于核对审核值，不能代替审核值的来源。

## 封存的合同

- 控制器、公共 `rust_compare.py`、四个原生 adapter 与 common 的实际文件字节。
- 语料、dev/test 数据、v1 数据冻结 manifest、故障脚本定义及其冻结 manifest；标签未改。
- SYSTEM、LIMITS、SCHEMAS、工具描述/权限、评分与恢复关键函数源码、原生 profile 声明。
- 固定上游 repository/revision、Rust 1.99 构建参数、四份 Cargo.lock；构建始终使用已验证快照中的锁及 `--locked`。
- `.gitattributes` 自身和精确 raw-byte 规则；跨 Windows/Linux checkout 保留原始 CRLF/LF 字节，原 v1 hash 保持有效。
- fixture/live 模式合同。live 固定 `qwen3.8-max`、既定阿里云 HTTPS 端点、关闭 thinking，campaign 最多 64 请求；原套餐确认、每题上限与 unknown 不退款规则继续执行。

profile 自身由外部 SHA 固定，不放进自己的文件 hash 列表，避免循环。受测框架实现允许演进，另外通过 source snapshot、上游树见证和产物 hash 绑定；文档和测试文件不作为运行授权输入。该机制用于可信入口的可复现合同与漂移拒绝，不是对恶意 Python 解释器、任意代码篡改的远程证明。

任何上述输入变化都应建立新 profile 版本并重新审核外部 pin，不能覆盖已发布版本后沿用其名称/旧结果。测试中的临时 manifest/pin 只是测试夹具，不是生产入口的自动授信功能。

## 验证封存

在仓库根目录运行；以下命令不编译、不发模型请求。`--preflight-only` 成功只表示合同通过，所有题仍是 not_run。

```powershell
$EvaluationProfilePin = 'b0ae71878f47934ac13ae31011fbe30f1918d50b7dc3165dee7d90c2d9e83856'
python tests/rust_four_area.py
python examples/benchmarks/rust_four_area.py `
  --profile examples/benchmarks/rust_four_area/profile-v2.json `
  --profile-sha256 $EvaluationProfilePin `
  --source-root D:\taskloom-evaluation\sources `
  --build-root D:\taskloom-evaluation\build `
  --output D:\taskloom-evaluation\profile-dev-1 `
  --split dev --mode fixture --preflight-only
python examples/benchmarks/rust_four_area.py `
  --profile examples/benchmarks/rust_four_area/profile-v2.json `
  --profile-sha256 $EvaluationProfilePin `
  --source-root D:\taskloom-evaluation\sources `
  --build-root D:\taskloom-evaluation\build `
  --output D:\taskloom-evaluation\profile-test-1 `
  --split test --mode fixture --preflight-only
```

完整 fixture/dev/test/live 命令见 [四类评测](rust-four-area-evaluation.md)。移除 `--preflight-only` 后才运行原生题。默认锁已随源码分发；外部 `--lock-root` 只能提供四份完全匹配的锁，不能改变 profile 的依赖合同。

缺 pin、hash 不符、源文件/评分/提示/schema/权限/上游 pin/锁变化都会在构建和派发前拒绝。拒绝仍写 `summary.json`，保留全部计划行、not_run 分母和拒绝原因。运行中变化会阻断下一次工具/模型派发，已发生的请求/效果继续保留，不退款、不抹去失败。

公开拒绝记录只包含固定 allowlist code 与异常类型，不回显原异常文本、配置内容或文件路径。`key_env` 必须是 1..128 字符的合法环境变量名；误填密钥字符串、变量缺失、JSON/文件错误都在构建与请求之前拒绝，且不把输入值写进回执。

最初的v2控制批次只新增封存预检及拒绝测试，没有在那个批次执行原生题，见
[profile v2 本地控制验收](acceptance/rust-evaluation-profile-v2-final-20261129.json)。
后续Windows三框架实际执行质量fixture24/24、故障8通过/1失败/3未知，另列于
[v6后续汇总](acceptance/four-area-followup-local-20261129.json)。这些是各自独立
campaign，原失败、未知、平台差异与源码/binary身份保留；本轮没有新增云模型请求。

后续Linux在同一固定profile与真实Rust1.99下实际运行Swiftide及Taskloom：质量
fixture16/16，故障5通过/1失败/2未知，共24行21通过/1失败/2未知。
Swiftide丢ACK写恢复失败；两者模型断连均保持未知。初次离线缓存缺包的24项
not_run另存；从本机已缓存、checksum匹配的依赖补入后才运行新campaign。
源码、ELF、首次失败及实际复现命令见[四类评测](rust-four-area-evaluation.md)和
[Linux独立回执](acceptance/rust-evaluation-profile-v2-linux-20261129.json)。
