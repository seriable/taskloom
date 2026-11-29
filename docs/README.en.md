# Taskloom documentation

[中文](README.md) | **English** | [Project home](../README.en.md)

## Start here

See the [current delivery and open gates](framework-local-followup.en.md) for this
increment's implementations, full-suite results and retained failures.

1. Follow the installation example in the [project README](../README.en.md).
2. Create a project from the [starters (Chinese)](starter-projects.md). The default
   model is a built-in deterministic fixture; it requires no downloaded model or API key.
3. After exercising ingestion, retrieval, reports, approval and recovery, configure
   your own live provider and explicitly authorized tools.

| Task | Guide |
| --- | --- |
| Bounded agent execution | [Runtime](agent-runtime.en.md) · [Checkpoints, approval and recovery](durable-runs.en.md) |
| Multi-step orchestration | [Workflows and PEER](workflows.en.md) |
| Retrieval and citations | [Knowledge](knowledge.en.md) · [Loaders and reranking](retrieval-extensions.en.md) |
| Incremental sources and vector storage | [Source sync (Chinese)](app-source-sync.md) · [pgvector (Chinese)](pgvector.md) |
| Reviewed memory | [Long-term memory](long-term-memory.en.md) · [Private sessions (Chinese)](private-sessions.md) |
| Skill packages | [Skills, templates and connectors](skill-packages.en.md) |
| MCP | [HTTP](mcp.en.md) · [stdio and resources](mcp-extensions.en.md) |
| Application and storage | [CLI/API/UI](application.en.md) · [Cross-project console](project-console.en.md) · [SQL stores](sql-storage.en.md) |
| Providers and credentials | [Native providers (Chinese)](native-providers.md) · [Explicit credentials (Chinese)](native-credentials.md) |
| Debugging | [Doctor (Chinese)](local-doctor.md) · [Run comparison (Chinese)](run-comparison.md) · [Replay (Chinese)](runtime-cassettes.md) |
| Deployment and clients | [Deployment (Chinese)](production-deployment.md) · [Client SDKs (Chinese)](client-sdks.md) |
| Validation | [Readable validation summary](validation.en.md) · [Known-case model regression](rust-known-regression.en.md) · [Earlier framework comparison](reviews/framework-comparison-20261128.en.md) |

The main guides above have Chinese and English versions. Advanced links may point
to Chinese-only or English-only material; their labels identify the language.
Read the [validation summary](validation.en.md) before opening raw receipts.
Large historical JSON files can exceed GitHub's preview limit; use the file's
download option when inspecting those records.

See the [contribution guide](../CONTRIBUTING.en.md) before making changes.
