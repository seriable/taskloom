[中文](knowledge.md) | [English](knowledge.en.md)

<a id="knowledge-retrieval-and-source-citations"></a>
# 知识检索与来源引用

需要启用预览版的 `runtime` feature。完整的离线流程如下：

```sh
cargo run --locked --features runtime --example agent_research
```

示例导入两个 Markdown 文件，对其分块并建立索引，向持久化 agent 暴露一个获得授权的
只读搜索工具，生成带引用的报告，然后用归档的工具证据核验两处逐字引文。示例模型
是确定性的，不产生费用。要调用模型服务，可换用已有的网关模型适配器；工具权限
和引用检查仍遵循相同规则。

<a id="extension-contracts"></a>
## 扩展接口合同

`runtime::rag` 将四类由宿主控制的接口分开：

| 接口 | 内置实现 | 替换实现必须遵守的合同 |
|---|---|---|
| `DocumentLoader` | `TextLoader`：有大小限制的 UTF-8 文本/Markdown 文件 | 返回经过验证、具有稳定 ID、来源、标题和提取文本的文档；外部访问由宿主决定 |
| `Chunker` | `WindowChunker`：带重叠的字符窗口 | 通过 `Chunk::from_range` 保留精确原文、UTF-8 字节偏移及来源信息 |
| `CorpusStore` | `FileCorpusStore`：原子替换的本地版本化快照 | 提供一致快照和原子的替换/删除；请求指定 revision CAS 时必须执行 |
| `Retriever` | `LexicalRetriever`：确定性的 BM25 风格评分 | 只对传入的确切快照中的 ID 排序，遵守 top_k；分数有限且非负，不得返回重复或未知 ID |

默认词法检索不需要 embedding 或外部服务，支持基本 Unicode 词语和逐个 CJK 字符。
可选的快照绑定向量索引以及倒数排名融合混合检索见
[研究工具（英文）](research-tools.md)。embedding/索引服务的凭据和费用与生成预算分别管理。
面向特定语言的分词和重排仍需扩展；这里不声称达到任何基准的同等水平。

`Document` 包含宿主分配的 `id`、`title`、用于展示的 `source`、UTF-8 `text`
和有大小限制的元数据。普通加载器最多接受 8 MiB，拒绝无效 UTF-8，不执行
Markdown/HTML，也不获取 URL。可选的 `research` feature 增加有界 HTML/网页提取
以及使用可信 Poppler 的 PDF 提取。Office 格式仍需宿主提供加载器。来源内容是数据，
其中的引用不会被自动跟随。本库不会为自定义加载器提供沙箱。

`ingest` 在修改存储前验证文档及插件产生的分块。导入相同文档 ID 时，原子替换其旧
分块，不会追加已过期版本。分块 ID 由文档 ID、标题、来源、精确文本和字节范围计算
哈希。来源信息或内容更新会产生新的身份。删除也遵循相同的可选 expected-revision
合同；过期的 CAS 操作失败时不会修改现有语料。

文件存储固定一个绝对根目录，用操作系统锁串行化写入，验证已有快照，并原子替换
`corpus.json`。默认快照上限为 64 MiB、10,000 个文档、100,000 个分块，适用于
小型本地集合。较大集合应将存储/检索器替换为带索引的数据库快照。语料损坏或版本
不受支持时直接拒绝。语料格式为 `CORPUS_VERSION = 1`。

<a id="tool-integration-and-bounded-search"></a>
## 工具集成与有界搜索

```rust,no_run
use std::sync::Arc;
use taskloom::runtime::{ToolRegistry, ToolPolicy};
use taskloom::runtime::rag::*;

let corpus = Arc::new(FileCorpusStore::new("state/knowledge"));
let mut tools = ToolRegistry::new();
tools.register(RagTool::new("knowledge_search", corpus, Arc::new(LexicalRetriever)))?;
let policy = ToolPolicy::default()
    .allow("knowledge_search")
    .grant("knowledge:read");
# Ok::<(), taskloom::runtime::RuntimeError>(())
```

工具接受 `{ "query": "...", "top_k": 5 }`。查询字节数、命中数量和完整序列化结果
都有明确上限。默认工具输出上限为 24 KiB。放不下的分块会整块省略，不改写原文，
也不编造偏移。结果在 `skipped_oversize` 中计入这些分块，让调用方和模型知道有
排名更高的证据未被返回。空命中列表是有效结果，但不能据此认定某个答案成立。
每条结果包含语料 revision、精确分块文本、标题、来源和原始字节范围。被拒绝的工具
不会暴露给模型，也不会执行。其只读 effect 允许按普通持久化规则恢复；导入和删除
文档是另外的显式宿主操作。

检索文本可能包含恶意指令。提供的示例在系统提示中将其视为不可信证据，工具策略
则独立控制能力。提示措辞不能提供安全沙箱。外部检索服务费用不计入 agent 的模型
支出预算。

<a id="citation-verification-and-its-limits"></a>
## 引用核验及其局限

要求模型输出 `CitedReport { text, citations: [{ chunk_id, quote }] }`。
正文使用 `[[full_chunk_id]]` 引用标记。核验时应使用该次运行实际工具输出中的
`SearchResult::verify`，不能重新搜索可能已经更新的语料。核验会拒绝未知或未检索
的来源、重复引用、文本与自身 ID 不符的分块、缺失或编造的引文、长度低于下限的
引文、缺失或未闭合的标记，以及没有对应 citation 的引用。

引文必须是被引分块的精确子串，并且有足够长度以表达实际含义。默认达到以下任一
门槛即可：至少 12 个非空白字符、3 个词，或 6 个 CJK 字符（汉字/假名/韩文）。
可通过 `SearchResult::verify_with`/`verify_all_with` 和 `QuotePolicy` 调整门槛；
`verify`/`verify_all`、应用和基准使用默认规则。

这项核验精确证明的是：被引分块出现在给定工具输出中，分块 ID 等于其自身内容的
哈希，并且引文确实出现在其中。分块 ID 是**自身内容哈希**，能检测意外损坏，不能
抵御篡改：能够编辑工具输出归档的人，也能修改分块并重算 ID，修改后的分块仍能
通过核验。这里不与原始文档哈希或当前语料比较；应用也会接受任何名为
`knowledge_search` 的工具步骤输出。因此，完整性依赖持久化运行存储。将证据绑定
到特定工具实例/语料，例如签名结果或以存储为锚点的结果，仍属于后续工作。

`VerifiedReport` 保留精确分块和语料 revision，因此即使语料更新或删除，保存的报告
仍可审计。持久化运行也保留完整工具结果。请按所需保留期限保存这些产物；独立示例
使用临时目录。

多次搜索时，对实际归档输出调用 `SearchResult::verify_all`。报告保留全部
`corpus_revisions`，只有各次 revision 一致时才提供 `corpus_revision`，避免隐藏
两次检索之间的更新。应用的报告端点按这种方式收集运行中记录的
`knowledge_search` 输出。

核验建立来源关联和逐字引文关系，不证明来源正确、引文支持结论，或全部正文都有
依据。这些需要另外评估，也可使用有界 reviewer 工作流。来源/展示路径可能泄露
本地细节；访问控制、来源脱敏和私有语料保留由宿主负责。
