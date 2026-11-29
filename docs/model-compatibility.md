# 按模型版本与能力记录兼容性

接口能表达一种协议，不等于该厂商所有模型、区域、账户或参数都通过验收。
下面区分实际云响应、本地协议控制与未运行项目；历史回执不因本批代码变化
而重新标记为当前源码通过。

| 对象 | generation / tools | stream / reasoning | cancel / usage | 证据与未验收 |
| --- | --- | --- | --- | --- |
| 阿里订阅 `qwen3.8-max`、用户指定compatible endpoint | 上一批 Rig/Swiftide/ADK/Taskloom 各5/5算术工具题 | 本批四类场景未据此认定通过；原生stream/思考模式未实云验证 | 原请求记录保留usage；超时/断连不推定为零费用 | 55次历史实际调用，见rust-framework-comparison回执；不是知识库/长任务质量结论 |
| 同一`qwen3.8-max`别名的本批冻结8题 | 四框架各7/8，共28/32，实际82次API请求 | 普通chat+函数工具，统一enable_thinking=false；stream/思考模式未测 | 返回用量均已观察；不替代厂商账单或剩余套餐额度 | 4个80元拒绝场景未达最终输出合同，均0业务效果；确切权重revision未知，见新live回执 |
| Responses / Gemini / Vertex / Bedrock / Azure固定协议fixture | 本地HTTP验证模型/部署绑定、宿主函数、schema拒绝 | SSE/CRC event-stream、续接签名/opaque state为本地控制 | 中断保留unknown/已知terminal usage；本地取消不证明远端未计费 | fixture中的model是测试标签，不冒充厂商真实版本兼容 |
| Gemini / Vertex embedding fixture | 有界请求、向量数/维度/identity/context拒绝 | 无generation能力推导 | App独立费用ledger；auth刷新后SQL失权实际HTTP0请求 | 确定向量不评价检索质量；真实模型/价格/限额待验 |
| STS/SSO、Google external account、Entra | 来源显式选择、HTTP/密码学控制 | 获取/刷新与绑定分别验证 | 无metadata/discovery/fallback | 尚未以真实云账号/外部IdP确认互操作，见native-identity-exchanges |

新测试应保留精确 endpoint/config的非秘密身份、model/deployment/version、
数据集split/freeze SHA、实际wire与计数、编译源码/lock/二进制、请求预算。
能力分别为 `passed / failed / unsupported / not_run / unknown`，不能因为
generation通过就补填stream/reasoning/cancel，也不能把缺失usage记为零。

冻结四类数据与原生框架控制见 `examples/benchmarks/rust_four_area/`。
程序真值和独立人工判断分开；test split不用于调prompt后再声称未见。
同一个故障在不同框架的持久化合同不同；不由外围脚本补出不存在的原生恢复，
也不据某个适配器结果推导框架在所有宿主配置下的通用保证。
