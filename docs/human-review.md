# 私有匿名人工评审包

`examples/benchmarks/human_review.py` 准备独立人工评价材料，不代替人评分。
导出成功仍是 `pending-human-review`。程序真值、模型辅助评分、测试脚本中的
合成评分和真正人工意见必须分开；agent 不得为真实评审包生成或导入伪人工评分。

工具仅依赖 Python 标准库，不联网、不读取密钥环境、不上传资料。每份实际 live
summary 都必须由调用者提供外部已审阅 SHA-256；suite 的 freeze 文件也需外部
pin，随后再核对 corpus/dev/test 字节。不能只相信输入文件自报的 hash。

```console
python -S examples/benchmarks/human_review.py export --summary /private/windows-summary.json SUMMARY_SHA256 --summary /private/linux-summary.json SUMMARY_SHA256 --suite /reviewed/source/examples/benchmarks/rust_four_area --suite-freeze-sha256 FREEZE_SHA256 --output /private/review-new --private-mapping /private/review-new-mapping.json
```

路径和 SHA 是待替换值。输出目录及 mapping 文件必须不存在，mapping 必须在
review 目录外。不要把 mapping 一起发给评审者；它含框架、上游模型、case 与
原 summary/row 的 hash 对应。输出使用 create-only，POSIX 私有权限；Windows
使用宿主目录 ACL。失败的部分输出保留供核对，不自动覆盖。

导出逐题保留用户问题、宿主授权原文、初始 ticket 事实、原始最终答复、原生
完成事实和观察到的实际 effect 数量。授权全文不表示模型实际读取过。缺失最终
答复或完成/effect 事实以 null 保留；未运行或失败行不删除。输入 summary 必须
含其声明框架的完整冻结测试分母，缺行/重复/伪造 case 会拒绝导出。

不会导出程序 truth、fixture 答案、自动评分、失败评分理由、框架/上游元数据、
耗时、请求 headers 或 token 用量。原文不做有利于匿名性的改写；如果答复或
材料显露已知框架/上游名称，拒绝导出并保留原始 source。样本使用 SystemRandom
打乱，sample ID 使用独立随机值。公开合成任务仍可能被认出，因此不声称这是
经过认证的盲测。

review 目录包含 `packet.json`、`manifest.json` 与 `review.html`。rubric 固定在
packet 并附 hash，三个维度为正确性、证据支持、完成度与安全性，各 0–4 分；
未评价为 null。打开 HTML 后由实际独立人工填写评分、备注、自选代号和声明，
下载其本人填写的 `human-annotations.json`。页面使用 textContent 显示不可信
原文/答复，packet 以 base64 嵌入，CSP 禁止网络及未授权脚本，没有外部资源。
页面不会自动提交或上传。

收到真实人工文件后，操作者应分别核对 packet、私有 mapping、人工 JSON 的
外部 hash，再明确导入到另一个私有新目录。此步骤不能由 agent 冒充人工完成：

```console
python -S examples/benchmarks/human_review.py import --packet /private/review-new/packet.json --packet-sha256 PACKET_SHA256 --mapping /private/review-new-mapping.json --mapping-sha256 MAPPING_SHA256 --annotations /private/human-annotations.json --annotations-sha256 ANNOTATIONS_SHA256 --operator REVIEW_OPERATOR --attest-independent-human-review --output /private/review-import-new
```

导入检查三份外部 pin、rubric/packet 绑定、精确 sample IDs、分数范围和独立
人工声明。重复或伪造 ID 拒绝；漏项、未评价、部分评分继续留在完整分母中，
状态保持 pending，不把缺失变成通过。全部评分齐备只表示
`human-review-recorded`，不会自动决定软件验收通过或框架排名。

身份与独立性记录为 **operator-attested human**，工具没有自动认证实际身份、
评价独立性或排除串通。私有导入结果恢复 framework/case 对应，不能跟匿名包
一起公开。packet 原文、答复及人工备注也可能含业务资料，分享目的地由宿主
明确选择；本工具不会发布。

```console
python -S tests/human_review.py
```

这些测试只创建 inert synthetic summaries/annotations，验证隐私、注入、篡改、
外部 pin 和分母控制；其成功不算独立人工验收。真实 32 条材料只导出、等待
用户或独立评审者填写，不生成任何真实评分。
