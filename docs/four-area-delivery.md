# 四项改进交付与待验收项

本文保留v5基线的源码与结果。之后新增的实现、v6安装/回归和真实组件验收见
[四项后续验收](four-area-followup.md)，旧回执不覆盖。

2026-11-29：四项的代码与本地集成验收已交付，Goal 仍为 active。
真实云身份、外部 IdP、Kubernetes、独立人工评价、长期生产 SLO 和历史短租约
失败归因尚未完成，不能写成四项全部解决，也不能据此宣称框架总体领先。

## 已交付与实际结果

| 项目 | 已交付 | 本轮实际结果 |
| --- | --- | --- |
| 生态与完整案例 | 固定来源有限 watch、增量 generation、删除/清空恢复、pgvector SDK/App、显式云身份交换、business 模板 | App 检索 18 项；真实 PG16.15/pgvector0.8.7 的 SDK/App 各 4 项（各含 1 项无需 PG 的控制）；身份交换 27 项本地控制；Windows/Linux 四模板分进程通过 |
| 开发体验 | 自检、失败阶段、inspect/diff、边界录制、冷历史播放、受控回放、新分支和新审批 | 5 项实际进程/强杀控制；两平台四模板的边界回放与新分支通过；复制已批准状态到新目录拒绝 |
| 可比较评测 | 冻结 dev/test、四类任务、四框架原生适配、同预算及相同故障脚本 | fixture dev16/16、test32/32；故障10通过/2失败/4未知；真实模型28/32、82次请求，用量未知0 |
| 发行与运行 | 源码 manifest/checksum、验证后安装、迁移/回退说明、SQL续租诊断、背压/滚动/断网演练 | 两平台源码包安装通过；180秒360任务完成一次；两后端背压各14/14；滚动全局3/3、两后端各13/13；断网/容量7/7 |

全部 feature/all-targets 测试为 **583通过、0失败、39忽略**；最小默认 feature
测试84通过。Rust1.86全功能/所有target编译、严格Clippy、rustdoc和fmt通过。
这些测试集有重叠，不能将表内各项简单累加。忽略项不算已通过；本轮另行执行的
真实 PG 和进程控制分别保留回执。

关键合同仍为 `default=[]`、核心 Rust1.86、派发前持久预算预留、精确审批、
scope隔离、未知费用不退款和未知副作用不自动重放。business 写入绑定本次检索
证据、完整已审报告和实际绝对目标目录，最终答复还须等于已确认写入的报告。

## 源码身份与证据

最终本地候选为 `candidate-source-v5`，版本 `0.2.0-alpha.1`：

```text
commit  37e581d7407f5ddc48cb1c201e6e3f5bd53e2784
tree    241ebfc591a31370f44c953c72622f5585856fd9
source-manifest.json SHA256
d8ea48a43e5c287ea83559ee05760134df374cdd20b2d1b1df16ea8cb60cf454
source.tar.gz SHA256
685f16005732ffc7eca2bc88bf513a661a510438d8bc9b0e55b57f88d96a67a6
```

归档含626个文件、5,326,797字节，位于本机
`D:/taskloom-four-area-20261129/source-bundle-v5`。它是未签名本地候选，
没有推送 GitHub、发布 crates.io 或声明维护者签名。候选 commit 位于独立本地
仓库，未向原工程 staging/index 加入这些文件。

[总验收回执](acceptance/four-area-local-20261129.json)绑定源码、原始证据SHA、
实际工具链和二进制；[真实模型回执](acceptance/rust-four-area-live-20261129.json)
与[原fixture回执](acceptance/rust-four-area-20261129.json)分开保存。
真实模型在v3运行；逐文件比对确认v3→v5的全部 `src/**`、Cargo文件、评测适配器
和冻结输入未变，变化为模板/安装器及文档；不冒称在v5重新请求了模型。

本交付文档、总回执、更新后的路线图/入门/操作文档及README入口是冻结后的
文档侧车，不在上述归档hash内。已验收的是v5源码；以后修改代码必须新建候选，
不能沿用旧hash冒称新代码已通过。旧失败目录和回执均保留。

原始测试目录可能含受控测试凭据、资料、录制和二进制，尤其
`production-v5/linux-private-final-evidence.tar`，只保留本机，不作为开源制品。

## 复现入口

以下在已核对的冻结源码中运行，构建目录显式放到足够容量的盘。

```powershell
$env:CARGO_TARGET_DIR='D:/taskloom-review-build'
$env:CARGO_PROFILE_DEV_DEBUG='0'
$env:CARGO_PROFILE_TEST_DEBUG='0'
$env:CARGO_INCREMENTAL='0'
cargo fmt --all -- --check
cargo test --locked --no-default-features
cargo test --locked --all-features --all-targets -- --test-threads=1
cargo +1.86.0 check --locked --all-features --all-targets
cargo clippy --locked --all-features --all-targets -- -D warnings
$env:RUSTDOCFLAGS='-D warnings'
cargo doc --locked --all-features --no-deps
python -S tests/clean_install.py
python tests/source_release.py
python tests/rust_framework_comparison.py
python tests/rust_four_area.py
```

四模板与两个平台安装命令见[入门模板](starter-projects.md)、
[干净源码安装](clean-source-installation.md)。Windows本轮安装使用Rust1.86，
Linux使用Rust1.99；滚动两个实际ELF均使用Rust1.95，不将不同编译器的检查混称。
安装使用已经可信缓存的依赖与已安装工具链，不宣称在没有依赖的空机器离线构建。

真实 PG 需先由宿主指定可丢弃数据库，显式设置私有
`TASKLOOM_TEST_PGVECTOR_URL`，再运行：

```console
cargo test --locked --all-features --test agent_pgvector -- --include-ignored --test-threads=1
cargo test --locked --all-features --test app_pgvector -- --include-ignored --test-threads=1
```

来源同步、收费边界、显式迁移和冲突处置见[来源同步](app-source-sync.md)、
[pgvector](pgvector.md)、[身份交换](native-identity-exchanges.md)。原生对照的冻结
版本、工具权限、模型参数和故障脚本见[评测说明](rust-four-area-evaluation.md)；
真实模型复现会使用套餐请求，离线检查不会自动触发它。

有限负载、背压、同schema滚动和断网复现见[操作验收](four-area-operations.md)、
[持久队列](durable-queue.md)、[滚动回退](same-schema-rolling.md)和
[网络容量演练](network-capacity-drills.md)。需使用新输出目录和宿主明确授权的
fixture，不能指向生产数据库。每次保留自己的contract和binary hash。

## 尚未通过或无法据此认定

- 真实模型四者各7/8，共同失败`test-expense-80`；业务效果均0，但输出格式/
  完成状态/报告状态不满足冻结合同，继续算失败。未在冻结测试题上调参后重算。
- 原生故障16项中2项失败、4项连接中断未知；host阻止重复effect不算原生去重。
  程序合成真值没有独立人工标注，模型别名的精确权重revision也未知。
- 180秒负载是有限本机低速控制，最终v5 p95为250.690ms，running峰值每项目1，
  open峰值2/1；它没有达到饱和。独立背压测试达到open24，running分别3/4，
  仍不证明真实推理吞吐、多机容量或长期生产SLO。
- 断网恢复样本1为保留未知预算后的安全停止，成功任务0、额外派发0；不能
  将安全控制通过写成业务恢复完成。实际旧新滚动限定同schema3、同冻结合同，
  不包含跨schema热升级。
- 历史600ms/700ms两次短租约失败缺少当时I/O/调度/DB时钟记录，仍未归因。
  新增诊断、同TTL重跑和注入故障通过不证明历史根因已修复。
- 真实STS/SSO/Google/Azure账号与外部IdP、Kubernetes、多机分区、云PG权限/TLS、
  pgvector TCP COMMIT ACK丢失、独立人工评价及长稳SLO仍需对应环境验收。
- 固定来源冲突仍要求显式迁移，没有自动rebase/来源撤权迁移器；live reader
  目前仅支持本地generation。pgvector为有界精确查询，未宣称大规模近似索引性能。

后续任务及勾选口径见[四项路线图](four-area-roadmap.md)。
