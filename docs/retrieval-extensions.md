**简体中文** | [English](retrieval-extensions.en.md)

<a id="explicit-source-loaders-and-bounded-reranking"></a>

# 显式来源加载器与有界重排

`runtime` 功能提供两个可选扩展点，不增加网络服务或默认 feature 依赖。现有文本/Markdown、网页/PDF、词法、向量及混合检索行为保持不变。

<a id="csv-jsonl-and-simple-eml-sources"></a>

## CSV、JSONL 与简单 EML 来源

`CsvLoader`、`JsonlLoader` 和 `EmlLoader` 实现 `DocumentLoader`，并共用 `StructuredTextLimits`（`max_bytes`、`max_records`、`max_fields`）。由宿主选择本地路径、稳定文档 ID 和标题。文件路径先规范化，再检查是否为普通文件，读取上限为 8 MiB；若输入超过宿主设置的更小字节限制，会在解析或写入语料前失败。无效 UTF-8 会被拒绝。加载器不会执行或获取 URL、公式、邮件指令、附件、命令或外部引用。

加载器**完整保留原始 UTF-8 文本，不作改写**。解析出的单元格或邮件字段不会被编造成新的可引用语句。文档 metadata 记录格式/profile 和原始来源 SHA-256；CSV/JSONL 还记录经过验证的记录/字段数量。标准 `WindowChunker`、CAS 语料导入、检索和引文验证器保留精确的 UTF-8 来源偏移量。表头可以被检索和引用，因为它确实存在于原始来源中。loader metadata 不会自动参与检索；只有明确配置的词法 metadata key 会参与。

支持的格式约束如下：

| 加载器 | 验证规则与范围 |
| --- | --- |
| CSV | 支持逗号分隔字段、双引号转义、带引号的多行字段、一致的列数，以及 LF/CRLF 记录结尾。未加引号字段中的引号、闭合引号后的多余字节、未闭合引号、NUL 或单独 CR 记录结尾都会失败。绝不求值单元格。记录数包含第一行，不会推断表头 schema。 |
| JSONL | 每个非空物理行必须是一个 JSON 对象。标量、数组、空白记录和不完整 JSON 都会失败，并受字段数与记录数限制。嵌套对象内容保留为原始 JSON，不会被展平为语义事实。 |
| EML | 仅支持简单、header 不重复、带 header/body 分隔符及非空正文的 UTF-8 纯文本邮件。有效字段之后允许折行 header。仅支持 `text/plain`、UTF-8/US-ASCII 字符集声明，以及缺省/7bit/8bit 传输编码。multipart、HTML、编码附件、base64/quoted-printable 正文及其他字符集需要显式 MIME loader，在此处会被拒绝。header 保持原样，不解码 encoded words。 |

```rust,no_run
use taskloom::runtime::rag::{CsvLoader, DocumentLoader, FileCorpusStore, WindowChunker, ingest};
# async fn example() -> Result<(), taskloom::runtime::RuntimeError> {
let source = std::path::Path::new("reviewed-policy.csv");
let document = CsvLoader::default().load(source, "policy-table", "Reviewed policy table").await?;
let store = FileCorpusStore::new("explicit-corpus-state");
let snapshot = ingest(&store, document, &WindowChunker::default(), Some(0)).await?;
# let _ = snapshot;
# Ok(()) }
```

宿主仍负责允许访问的来源路径和操作系统权限。loader 失败会在 `ingest` 之前返回，因此格式错误的输入不会替换已有的有效语料。大型集合、SQL/对象存储访问、OCR 和任意 MIME 解析不属于这些有界文本加载器的范围。可选 DOCX 格式约束见下文。

<a id="reranking-composition"></a>

## 组合重排

`Reranker` 是宿主显式注入的组件。它接收经过验证的快照、查询和符合条件的候选排名，可以对这些 ID 重新排序或省略其中部分。`RerankingRetriever::new(inner, reranker, candidates, max_candidate_bytes)` 实现现有的 `Retriever` trait，因此可与标准 `search` 和 `RagTool` 一起使用，无需改变引用或权限 API。

包装器先验证整个快照，再向后端请求最多 20 个结果，并在选取配置数量的前几个候选之前，验证返回的**每一个** ID/score。重复或未知 ID、负数或非有限 score、过大的后端排名列表，以及损坏的 chunk 都会失败，即使有问题的项不会进入最终 top-k。候选数量必须为 1..20（与现有查询上限相同），并覆盖所请求的 top-k。选中 chunk/metadata 的序列化大小会在重排器执行前受 `max_candidate_bytes` 限制（128 bytes–16 MiB）。后端结果为空时，不会调用重排器。

重排后的结果必须是实际候选 ID 的不重复子集，score 必须为有限的非负数，且数量有界。包装器按 score 降序排列；同分时按绑定来源的 chunk ID 排序，再应用请求的 top-k。重排器不能恢复被上游精确标识符、权限或其他宿主过滤器排除的文档，也不能替换来源正文或引用身份。必需的宿主过滤器应放在后端链中，并继续保留标准 `search` 的结果字节限制。

`LexicalReranker` 是可复现的本地基线。它使用现有 `LexicalConfig`：查询别名只扩展一次，去除停用词，并为启用的正文/标题/允许的 metadata 字段使用宿主选择的权重。每个字段的得分为其中出现的不同查询词所占比例，再乘以该字段权重。不含任何重叠词的候选会被省略。这是词法重叠，**不是**语义 cross-encoder、相关性证明，也不构成优于现有检索配置的改进声明。

```rust,no_run
use std::sync::Arc;
use taskloom::runtime::rag::{LexicalRetriever, LexicalReranker, RerankingRetriever};
# fn example() -> Result<(), taskloom::runtime::RuntimeError> {
let retrieval = RerankingRetriever::new(
    Arc::new(LexicalRetriever), Arc::new(LexicalReranker::default()), 20, 256*1024,
)?;
# let _ = retrieval;
# Ok(()) }
```

后端身份、重排器身份和两个限制共同绑定组合身份。自定义实现若不提供稳定且非秘密的身份，就会传递 `None`；包装器不会编造模型、索引或账户身份。宿主必须显式绑定自定义服务/模型版本、租户/账户和策略。

不会隐式创建 HTTP cross-encoder 客户端、查询凭证或发起付费请求。单独可选的 [HTTP 重排适配器（英文）](reranking-provider.md)提供自己的本地持久化费用 ledger，以及只允许精确输入的服务约束；它不借用生成/embedding 预算。自定义重排器属于可信宿主代码，也承担同样的责任：在派发**之前**持久化预留单独定价的支出，保留未知结果，为请求/期限设置边界，并遵守声明的端点、模型和权限策略。候选上限描述的是此包装器的输入；它不是对可访问整个可信快照的任意宿主自定义代码的 sandbox。

<a id="verification"></a>

## 验证

`cargo test --locked --features runtime --test agent_loaders --test agent_rerank` 执行真实的文件加载→语料导入→搜索→精确引用流程，包括多字节来源偏移量；格式/边界错误时拒绝替换语料；将后端较弱的结果重新排序；对所有返回结果验证损坏；重排器注入候选；上游标识符排除；查询别名/停用词/字段配置；以及组合身份变化。这些测试验证行为和来源完整性，不证明跨领域检索质量更优。

<a id="optional-docx-wordprocessingml-extraction"></a>

## 可选 DOCX WordprocessingML 提取

启用独立的 `office` feature 后可使用 `DocxLoader` 和 `DocxLimits`。它在进程内使用固定版本的 ZIP/XML 库，绝不启动 Microsoft Office、shell、宏引擎或网络获取器。默认/最小库用户不会引入 Office 依赖。本包仅支持 **DOCX 主体文本**，不声称支持 XLSX/PPTX、OCR、任意 MIME、修订痕迹保真、页面布局、页眉/页脚/脚注、图像理解或完整 Office 文档能力对齐。

宿主选择明确的本地文件。`DocxLimits` 限制压缩来源大小（默认 8 MiB）、条目数量（默认 256）、单条目解压后大小（默认 8 MiB）、总声明/实际解压大小（默认 32 MiB）和 XML 深度（默认 128）。每个条目都会在自身大小限制内读取到 EOF，因此未使用部分的 CRC 错误也会失败。支持的压缩方法为 Stored/Deflate。不安全、绝对、路径穿越、反斜杠或盘符路径，大小写折叠后重复的名称，符号链接/设备、加密条目、已知 VBA 宏、ActiveX 和嵌入 OLE 部分都会被拒绝。主内容类型必须是非宏 DOCX 类型。ZIP 部件不会被提取为文件系统文件，也不会执行。

所有 XML/relationship 部件都必须是 UTF-8，并通过匹配且有界的嵌套验证。DTD/entity 声明、未知 entity、格式错误的 XML、过多属性或元素名称，以及不支持的编码都会失败。内置 XML 转义和数字字符引用会被解码到提取快照中。外部 relationship 目标、processing instruction 和文本 URL 仍然只是数据，加载器绝不跟随它们。初始 WordprocessingML 格式约束使用标准 `w:` 前缀及其精确的 transitional namespace，明确不支持 strict/其他前缀变体。主文本内部的 namespace 重新绑定会失败。

从主体提取 `w:t` 文本。段落/换行符加入换行，制表符和表格单元格边界加入 tab，表格行加入换行。XML tag、样式和 instruction-text 字段不会被当作文档可见正文引用。这是一套确定性的提取策略，不是页面保真渲染，也不是语义真实性检查。

得到的 `Document.text` 是**提取出的 UTF-8 快照**。其 metadata 记录压缩包 SHA-256、提取文本 SHA-256、格式/策略和已配置限制。`Document.source` 包含明确的提取版本/压缩包/文本指纹片段。即使提取出的段落字符串相同，修改非文本压缩包内容仍会改变来源/chunk 身份。标准 chunk 字节偏移和精确引用指向提取出的文本快照，而不是 ZIP 字节或原始 XML 标记。审计引用时，应复现并检查该快照；不要声称提取引文是压缩 Office 文件中的某段字节范围。

```rust,no_run
# #[cfg(feature="office")]
# async fn example() -> Result<(), taskloom::runtime::RuntimeError> {
use taskloom::runtime::rag::{DocxLoader, DocumentLoader};
let document = DocxLoader::default()
    .load(std::path::Path::new("reviewed-policy.docx"), "word-policy", "Word policy")
    .await?;
# let _ = document;
# Ok(()) }
```

`cargo test --locked --features office --test agent_docx` 使用真实 ZIP fixture，覆盖 Unicode、entity、段落、表格、精确的提取文本引用、压缩包来源变化、路径/符号链接/宏、XML DTD/未知 entity/深度、未使用部分损坏，以及解压大小/数量/CRC 限制，并核对加载被拒绝后语料保持不变。这些是真实的解析器/文件/语料控制，不是 Office 应用互操作认证。来源路径和文件权限仍属于宿主策略。解析在现有 blocking worker 中运行，并受输入/结构大小约束；它不是面向恶意输入的进程隔离边界。
