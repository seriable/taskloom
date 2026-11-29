# taskloom

Taskloom is a typed Rust runtime for LLM tasks and agents, with explicit budgets,
tool permissions, approvals, durable recovery and source citations.

[![CI](https://github.com/seriable/taskloom/actions/workflows/ci.yml/badge.svg)](https://github.com/seriable/taskloom/actions/workflows/ci.yml)

**[中文](README.md) | English**

`main` contains ongoing early source-preview development. See the
[current update notes](docs/source-preview-20261130.en.md) for validation and
upgrade limits. Independent human review is deferred; real cloud/organization
identity, physical multi-host and long-term production acceptance remain open.

Browse the [documentation index](docs/README.en.md) for English guides and clearly marked Chinese-only references.

The [current local follow-up](docs/framework-local-followup.en.md) adds encrypted shared
browser sessions, explicit refresh, HNSW/IVFFlat and a project console. Windows passed
623 tests and a complete identical-binary Linux retest passed 626, with 56 ignored
on each. Initial Linux lease failures remain unattributed. The known-case Qwen
regression passed 8/8; this is not an unseen or cross-framework ranking.

Start with the [runnable templates (Chinese)](docs/starter-projects.md) for ingestion, retrieval,
cited reports, exact approval and a business write. Optional capabilities include
[incremental source synchronization (Chinese)](docs/app-source-sync.md), [pgvector (Chinese)](docs/pgvector.md),
[explicit cloud identities (Chinese)](docs/native-identity-exchanges.md) and
[controlled boundary replay (Chinese)](docs/runtime-cassettes.md).

New optional packages include [native generation (Chinese)](docs/native-providers.md) and
[embeddings](docs/native-embeddings.md), [MCP stdio/resources](docs/mcp-extensions.en.md),
[loaders/reranking](docs/retrieval-extensions.en.md), [private sessions (Chinese)](docs/private-sessions.md),
[explicit semantic-memory SDK (Chinese)](docs/semantic-memory.md), [signed skills](docs/skill-registry.md),
[OIDC/PKCE (Chinese)](docs/login-service.md), [deployment sources (Chinese)](docs/production-deployment.md)
and [Python/TypeScript clients (Chinese)](docs/client-sdks.md). Organization IdPs, production Kubernetes,
multi-region recovery and held-out human evaluation remain separately unverified;
two local multilingual retrieval campaigns did not pass every frozen quality gate.

The opt-in [durable MCP SDK (Chinese)](docs/mcp-durable-recovery.md) retains SQL-owned
original-session results and cursors without replaying tools POSTs; callbacks
are explicitly unsupported in this mode. [Same-schema rolling/revert (Chinese)](docs/same-schema-rolling.md),
[actual local monitoring (Chinese)](docs/operational-metrics.md), [source compatibility (Chinese)](docs/source-compatibility-matrix.md)
and [offline source-signing preparation (Chinese)](docs/source-release-preparation.md) each
state their precise local acceptance limits. They do not establish arbitrary
cross-version upgrades, automatic cloud failover or production SLOs.

Typed, replayable LLM task execution for Rust pipelines, with **token budgets
and call accounting**. Requires Rust 1.86 or newer.

Create a runnable project with `taskloom new my-agent --template research --taskloom-path /absolute/path/to/taskloom`.
The `research`, `knowledge`, and `approval` [starters (Chinese)](docs/starter-projects.md)
include durable state, exact approvals, failure traces, and read-only history playback.
Their default model is an offline integration fixture; live use requires explicit configuration.
[Native streams and reasoning continuation (Chinese)](docs/native-providers.md), optional
[AWS SigV4 / Vertex ADC (Chinese)](docs/native-credentials.md), and a pinned
[Rust framework comparison (Chinese)](docs/rust-framework-comparison.md) document their supported boundaries.

taskloom runs *typed model tasks*: a task says what is its own (a label,
prompts, the models it may use, how its answer becomes a typed value) and
taskloom does the rest the same way for every task: model fallback, a
resilient JSON protocol, deadlines, hedging, circuit breakers, budgets, a
call ledger, and record/replay of every answer.

The default API executes one structured answer per task; your code controls
the pipeline. The optional `runtime` feature adds a bounded native tool-calling
agent loop with explicit permissions, execution events and run-wide limits.
These optional layers are part of the `v0.2.0-alpha.1` preview; `v0.1.0` predates them.
See [the runtime guide](docs/agent-runtime.en.md) and the offline
`agent_loop` example. Persistent checkpoints, approval and recovery are
available through [DurableAgent](docs/durable-runs.en.md). [Sessions and context
compression](docs/sessions-and-context.md) retain full history across bounded
model turns. [Durable workflows](docs/workflows.en.md) add parallel/conditional
DAGs and bounded planner/executor/writer/reviewer collaboration (`agent_peer`).
[Reviewed long-term memory](docs/long-term-memory.en.md) adds scoped facts and
preferences, explicit native extraction, operator conflict review and erasure,
with bounded recall into new sessions. [Final-output contracts](docs/final-output.md)
validate JSON or exact citation provenance before success and bound repairs
within the original model budget and narrowed permissions.
[Data-only skill packages](docs/skill-packages.en.md) add exact dependency/content
pins, explicit host grants and reusable role/workflow templates. Source MCP
examples exercise live repository metadata and approved, recoverable note writes.
The development checkout also includes [journal diagnostics](docs/observability.md),
local trace/retrieval/evaluation views and explicit default-off OTLP export.
Parent trace projections have actual Collector acceptance; persistent trace
identity is bound for new managed children and retained across standalone
inspection. Legacy journals keep their original unbound format.
[Knowledge retrieval](docs/knowledge.en.md) supports pluggable ingestion, chunking,
retrieval and exact source citations (`agent_research`). See the
[roadmap](docs/agent-roadmap.md) for acceptance checks and external validation.
The optional [`mcp` integration](docs/mcp.en.md) binds explicitly configured
Streamable HTTP tools to the same permission, approval and recovery controls.
The optional [`app` host](docs/application.en.md) adds an installable CLI,
bearer-authenticated local API and operator UI. Install from this development
checkout with `cargo install --path . --locked --features app`, then run
`taskloom init taskloom.json`. These features are not in the `v0.1.0` tag.
The opt-in [`database` stores](docs/sql-storage.en.md) persist SDK runtime,
knowledge and reviewed-memory state in SQLite/PostgreSQL. The separate
[project-scoped JSON service](docs/multi-user-service.md) uses SQL identities,
roles and live token revocation; its project Applications still use file
journals by default or explicitly configured [SQL Application stores](docs/sql-application.md).
SQL-backed [project generation quotas](docs/generation-quota.md) reserve cost
and outstanding attempts transactionally across processes. Explicit
[durable queues and workers](docs/durable-queue.md) retain approval/recovery
occupancy and fence abandoned processes.
The follow-up [preview delivery checklist](docs/preview-delivery-roadmap.md)
tracks actual task evaluation, release delivery and the next application/tool
increments. [Task benchmarks](docs/task-benchmarks.md) provide versioned outcome
checks and campaign budgets with explicit offline/provider provenance.
The [native local evaluation](docs/native-evaluation.md) retains actual Qwen API
and LangGraph trials, including failures and the limits of those comparisons.
See the [current readiness assessment (Chinese)](docs/readiness.md) and
[readable validation summary](docs/validation.en.md) for actual
Windows/Linux checks, realistic-corpus retrieval, long-session recovery and
source-relative answer evaluation. Exact quotations and model review do not
guarantee factual accuracy; these results establish no overall framework ranking.

## What you get

| | |
|---|---|
| **Typed tasks** | `AgentTask` / `PromptTask`: prompts in, a validated Rust value out. Validation is part of decoding: a refused answer moves on to the next model. |
| **Model chains** | `TaskSpec::new("small").then("large")`, with named models or roles (`ModelChoice::role("writer")`) resolved per call. |
| **Resilient JSON** | Structured request → re-seeded retry → plain-text turn whose JSON object is recovered locally. Overflow, auth and content refusals fail at once. |
| **Gateway** | Budget pre-check (requests over the task's token budget are refused *before* sending), per-provider concurrency, per-model circuit breakers with half-open probes, transient retry with backoff (≥ 30 s on HTTP 429), fallback chains, call statistics. |
| **Deadlines & hedging** | A deadline for the whole task; a late copy of a slow request raced against it. |
| **Call ledger** | Where the model time of a stage goes, by task kind, across spawned tasks. |
| **Record / replay** | Record every answer once; re-run your code offline over the same answers. Replay never sends a request. |
| **Step cache** | A validated answer of an opted-in task is served again for the same request, so a resumed job does not pay twice. |
| **Schemas & repair** | `TaskSpec::schema(..)` (or `schema_of::<T>()` with feature `schemars`) is sent to providers that enforce one; `.repair(n)` sends a rejected answer back with the reason, up to *n* times, before the next model. |
| **Streaming & idle timeouts** | A progress callback receives answer text as it streams; an attempt that goes quiet for N seconds fails as transient instead of waiting out a long timeout. |
| **Tokens & cost** | Provider-reported usage on every outcome, in the call ledger per task kind, and priced by your `PriceTable`. |
| **Cancellation** | `CancelToken`: a cancelled run drops its in-flight requests (hedged copies too) at once. Give it to one agent, or make a whole job cancellable with `cancel::scope(token, job)`. |
| **Embeddings** | `Agent::embed` through the same gateway, recorded and cached per input text. |
| **Evaluation** | Re-run recorded requests with a changed prompt or model and judge the answers (`Unchanged`, or a pairwise `ModelJudge`). |
| **Tracing** | `tracing` spans per task and per attempt, named after the OpenTelemetry GenAI conventions (`gen_ai.request.model`, `gen_ai.usage.input_tokens`, ...). |
| **Agent runtime (optional, preview)** | Native tool conversations, schema-checked tools, explicit permissions, bounded decisions/tool calls/time/model spending, execution events and reports. |
| **Durable collaboration (optional, preview)** | Atomic checkpoints, exact-input approvals, explicit effect reconciliation, sessions/context, parallel/conditional workflows and bounded PEER review. |
| **Knowledge and tools (optional, preview)** | Pluggable ingestion/chunking/retrieval, exact source citations, local lexical search and explicitly bound MCP HTTP tools. |
| **Application host (optional, preview)** | Installable CLI, authenticated run/workflow/session/knowledge API and operator UI for role handoffs, review revisions, budgets, approvals and recovery. |
| **Research sources (optional, preview)** | Origin-granted web search/fetch, bounded PDF extraction, snapshot-bound vector indexes and hybrid retrieval; [configuration and validation](docs/research-tools.md). |
| **Isolated Python (optional, preview)** | Explicit audited Linux-container worker, bounded resources and exact-code approval; [contract and real-container acceptance](docs/sandbox.md). |
| **Typed errors** | `TaskError` / `ModelError` kinds (transient, context overflow, schema mismatch, auth, content rejected, misconfigured, deadline, cancelled). Branch on the kind, never on message text. |

## Quick start

```toml
[dependencies]
taskloom = { git = "https://github.com/seriable/taskloom", tag = "v0.2.0-alpha.1", features = ["openai"] }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

```rust
use std::sync::Arc;

use taskloom::openai::OpenAiCompatible;
use taskloom::{
    json_value, Agent, Environment, Gateway, GatewayTransport, PromptTask, Protocol, TaskSpec,
};

#[tokio::main]
async fn main() -> Result<(), taskloom::TaskError> {
    // One gateway per process: breakers and concurrency are per provider.
    let gateway = Arc::new(Gateway::default());
    let provider = OpenAiCompatible::new("https://api.openai.com/v1", std::env::var("OPENAI_API_KEY").unwrap());
    let transport = GatewayTransport::new(gateway, provider);
    let environment = Environment::new();
    let agent = Agent::new(&transport, &environment);

    let task = PromptTask::new(
        "summary",
        TaskSpec::new("gpt-4o-mini", Protocol::ResilientJson, 0.2, 400).then("gpt-4o"),
        r#"Summarize in one sentence. Answer {"summary": "..."}."#,
        "taskloom runs typed LLM tasks with fallbacks and replay.",
        json_value,
    );
    let summary = agent.run(&task).await?;
    println!("{summary}");
    Ok(())
}
```

A task with logic of its own implements `AgentTask` — see
[`examples/basic.rs`](examples/basic.rs) for a typed task whose validation
hands a bad answer to the next model.

## Record and replay

```rust
use taskloom::{Environment, Recording};

// Record: answers come from the provider and are written to the directory.
let recording = Environment::new().with_recording(Recording::Record("answers/".into()));
// Replay: nothing is sent; a request without a recording fails.
let replay = Environment::new().with_recording(Recording::Replay("answers/".into()));
// Or from the environment: TASKLOOM_RECORDING=record|replay, TASKLOOM_RECORDING_DIR=...
let from_env = Environment::new().with_recording(Recording::from_env("TASKLOOM"));
```

A request is identified by its label, model, protocol, options, temperature,
output-token limit, schema, retry salt, prompts and the size and modification
time of every file it sends, so a changed prompt or a rewritten image is a new request. See
[`examples/record_replay.rs`](examples/record_replay.rs).

Recordings and step-cache entries also retain the model that actually served
the answer, including gateway fallback models. `TaskOutcome::model` reports
that model on live calls, cache hits and replay; `models_tried` counts entries
in the task's own model chain, excluding internal gateway retries/fallbacks.
Routing transports can implement `Transport::send_with_metadata` to report
their serving model; existing transports can keep implementing `send` alone.

The request-key and transport-namespace corrections change recording/cache
filenames: entries written before them must be recorded again. Replay fails on a missing entry
and never falls through to a live request. Records without serving-model
metadata use the requested model when read under a current key.

Built-in transports isolate stores by endpoint, provider protocol settings,
model routing and transport settings. Use `.with_cache_namespace("tenant-a")`
for tenant-specific routing or a custom HTTP client whose settings change
answers; never put credentials in the namespace. Custom transports can
override `Transport::cache_namespace` (forwarded through `&T` and `Arc<T>`).
Stores contain prompts and answers; keep their directories out of source control.

Writes serialize cooperating processes per task label using a persistent
`.taskloom-store.lock` file, unique temporary files and atomic replacement, with bounded retries
for temporary Windows file-sharing conflicts. A recording failure returns
`TaskError::Storage` immediately; a failed optional step-cache write is logged
and does not discard a valid answer.

## Budgets and the gateway

```rust
use taskloom::gateway::{ModelProfileOverride, ModelRegistry, TaskEntry, TaskRegistry};
use taskloom::{Gateway, GatewayConfig, Locale};

let gateway = Gateway::new(GatewayConfig {
    // Labels starting with "summary" may send at most 16K input tokens.
    tasks: TaskRegistry::new([TaskEntry::bounded_text("summary", 400, 0.2)]),
    // Model limits and fallback chains (built-in profiles cover the common families).
    models: ModelRegistry::new().with_overrides(vec![ModelProfileOverride {
        id: "gpt-4o-mini".into(),
        fallback_chain: Some(vec!["gpt-4o".into()]),
        ..Default::default()
    }]),
    locale: Locale::English,
    ..GatewayConfig::default()
});
```

The gateway wraps *any* transport through an attempt closure
(`Gateway::execute`), so you can put your own HTTP client behind it.

Time limits, from narrow to wide:

- `AttemptTimeout` (or `CallContext::attempt_timeout`) limits one request
  once it holds a concurrency permit. Waiting for the circuit breaker or for a
  permit is not part of it, so a batch that queues behind the provider's
  concurrency limit is not failed for queueing.
- `TaskSpec::deadline` limits the whole task: protocol turns, repairs and the
  model chain.
- A task entry's whole-call limit (`TaskEntry::with_timeout(seconds)`) also
  covers queueing, backoff, retries and the gateway's fallback chain. It is
  **off by default** (`timeout_seconds = 0`); set it above the attempt timeout
  times the attempts you expect. When both it and `TaskSpec::deadline` are set,
  the shorter wins.

An expired task limit stops the task with `TaskError::Deadline` and never
starts another fallback; direct gateway calls get `ModelError::Deadline`.

## Providers

| Feature | Provider | Notes |
|---|---|---|
| `openai` | `openai::OpenAiCompatible` | OpenAI and compatible gateways: chat completions (JSON mode or `json_schema`), SSE streaming with usage, embeddings. |
| `anthropic` | `anthropic::Anthropic` | Messages API: structured outputs via `output_config.format`, SSE streaming, `anthropic-version: 2023-06-01` (no sampling parameters unless `with_sampling(true)`). |

Both run behind `GatewayTransport`, so budgets, breakers, retries,
fallback chains, costs and spans apply the same way.

OpenAI `message.refusal`, streamed `delta.refusal` and `content_filter`
responses are classified as content rejection while retaining reported usage.
An OpenAI stream must contain `[DONE]` or a nonempty `finish_reason`;
Anthropic requires `message_stop`. EOF before completion is transient and
is never recorded or cached as an answer. Progress deltas remain provisional
until the task succeeds. The stricter protocol checks version provider store
namespaces, so OpenAI/Anthropic recordings made before this fix must be regenerated.

Embeddings retry transient failures on the requested model only: automatic
cross-model fallback is disabled because vector spaces are not interchangeable.
The runner validates vector dimensions and finite values before caching them,
including batches with partial cache hits. Provider API capabilities vary by
model and endpoint; verify schema and sampling support on your deployed models.

## Cost, progress, repair and cancellation

```rust
use taskloom::gateway::{ModelPrice, PriceTable};
use taskloom::ledger::CallLedger;
use taskloom::{CancelToken, GatewayConfig};

let gateway = Gateway::new(GatewayConfig {
    prices: PriceTable::new([ModelPrice::new("claude-opus-5-5", 4.0, 20.0)]),
    ..GatewayConfig::default()
});
// ...
let progress = |_label: &str, _model: &str, delta: &str| print!("{delta}");
let token = CancelToken::new(); // token.cancel() from anywhere stops the run
let agent = Agent::new(&transport, &environment)
    .with_progress(&progress)
    .with_cancel(&token);

// The task's spec asks for one repair turn: TaskSpec::new(..).repair(1)
let ledger = CallLedger::new();
let outcome = ledger.scope(agent.run_traced(&task)).await?;
println!("{} tokens, cost {:.4}", outcome.usage.input_tokens, outcome.usage.cost());
println!("{:?}", ledger.snapshot().total_usage());
```

See [`examples/production.rs`](examples/production.rs) (offline) and
[`examples/anthropic.rs`](examples/anthropic.rs).

Usage reported with a response is counted even if its JSON, refusal status,
or embedding count is rejected. Failed tasks expose that usage through the
call ledger and gateway statistics; successful tasks also include prior
answered attempts in `TaskOutcome::usage`. Missing provider usage, unfinished
streams and cancelled requests cannot be priced reliably. These counters
are accounting, not a job-wide currency spending limit.

## Evaluating a prompt change

Recordings keep each answer with its request. Re-run them with a variant
and judge the new answers against the recorded ones:

```rust
use taskloom::eval::{evaluate, load_cases, Candidate, ModelJudge};

let cases = load_cases("answers/".as_ref());
let judge = ModelJudge::new(judge_agent, "claude-opus-5-5", "Which summary is more faithful?");
let report = evaluate(&agent, &cases, |case| Some(Candidate {
    system_prompt: new_prompt.clone(),
    ..Candidate::from_case(case)
}), &judge, 4).await;
println!("better {} / worse {} / ties {}", report.better, report.worse, report.ties);
```

`Unchanged` instead of a model judge turns this into a regression check.
See [`examples/eval.rs`](examples/eval.rs).

## Tracing

Every task runs in a `gen_ai.task` span and every provider attempt in a
`gen_ai.request` span, with `gen_ai.request.model`, `gen_ai.usage.*`,
`error.type` and taskloom's own fields. Add a `tracing-opentelemetry` layer
to export them to any OpenTelemetry backend.

## Your own transport

Implement `Transport` to send requests your way (another provider SDK, a
queue, a test double), and `ModelResolver` to map roles to models:

```rust
use futures_util::future::BoxFuture;
use taskloom::{Answer, Request, TaskError, Transport};

struct MyTransport;

impl Transport for MyTransport {
    fn send<'a>(&'a self, request: Request<'a>) -> BoxFuture<'a, Result<Answer, TaskError>> {
        Box::pin(async move {
            // request.model, request.system_prompt, request.user_prompt,
            // request.images, request.format, request.options ...
            todo!()
        })
    }
}
```

Transport-specific settings travel as typed options:
`ProtocolSpec::new(Protocol::Json).with_option(MyTimeoutPolicy(30))`, read
back with `request.options.get::<MyTimeoutPolicy>()`. `FnTransport` answers
from a closure — handy for tests.

## Examples

```text
cargo run --example basic          # a typed task with validation and fallback, offline
cargo run --example record_replay  # record once, replay offline
cargo run --features runtime --example agent_loop  # native tool loop, offline
cargo run --features runtime --example agent_resume # checkpoint and approval, offline
cargo run --features runtime --example agent_session # persistent turns and compressed input
cargo run --features runtime --example agent_peer # four durable roles, approvals and review
cargo run --features runtime --example agent_research # local knowledge with verified quotes
cargo run --features app --bin taskloom -- --help # installable API/CLI/UI host
OPENAI_BASE_URL=... OPENAI_API_KEY=... OPENAI_MODEL=... \
  cargo run --features openai --example openai
```

## Status

The published `0.1` and `0.2.0-alpha.1` tags are immutable preview snapshots;
this development checkout includes later optional capabilities with
[source-bound local acceptance](docs/validation.en.md). The API may still change.
taskloom was extracted from a production video pipeline with some sixty model tasks.

This release is distributed on GitHub; the installation example pins its Git
tag. It has not been published to crates.io. The tagged single-task API reports
costs without imposing a whole-job currency cap. The preview runtime adds
explicit model-spend reservations and workflow-wide allocations with known
prices; independent external tool/service charges remain outside that cap.
Live-provider interoperability and large-scale load testing are separate from
offline checks.

Local Windows and Linux all-feature tests and Rust 1.86 tests pass. Hosted
GitHub CI has not completed validation; its live status is shown by the badge.

See [the readiness assessment (Chinese)](docs/readiness.md) for verified checks,
external validation and the boundaries of the task API and agent framework.

Contributions are welcome; see [CONTRIBUTING.md](CONTRIBUTING.en.md).

The [2026-11-29 four-area delivery (Chinese)](docs/four-area-delivery.md) and
[validation summary](docs/validation.en.md)
record the newer local candidate: 583 Windows all-feature tests passed, zero
failed, 39 ignored. Each of four native Rust frameworks passed 7/8 bounded live
model cases; this does not establish a general ranking. Real cloud identities,
independent human evaluation, production long-term SLOs and attribution of two
historical short-lease failures remain unverified. No new public release was made.

The subsequent [v6 follow-up (Chinese)](docs/four-area-followup.md) adds ordinary-run
comparison, a zero-dispatch local doctor, explicit source-authorization migration
and a sealed evaluation profile. Windows passed 601 tests; Linux revalidation
passed 604, with 42 ignored on each platform. The original Linux 2-second
deadline failure is retained with its cause unresolved. Local official Keycloak
software passed 30 controls; a fresh local kind run passed 17 application and 6 Helm
controls through the public acceptance CLI. These single-host/development results
do not certify organization IdPs, production TLS, NetworkPolicy or production SLOs.
Independent human evaluation remains pending.
The [validation summary](docs/validation.en.md)
also records Linux Rust 1.86 core-library tests (64 passed), the all-feature/all-target
compiler check, and the source6 one-hour offline run: 720/720 jobs completed once,
zero failures. The single-host workload does not establish production SLOs.

The latest source9 package was rebuilt with Rust 1.86 on Windows and Linux,
with 31 installation/offline business commands per platform and all 726 source
files verified. See the [source-bound installation receipt](docs/acceptance/source-package-local-20261129-v9.json).
This private candidate has not been published; older operational results retain
their original source identity.
The same production inputs also completed a separate public CLI one-hour run:
720/720 jobs once, zero failures, scoped project catalogs and six processes within
prior resource bounds. See the [operational receipt](docs/acceptance/source8-public-cli-local-20261129-v2.json).
The local offline workload does not establish saturation capacity or production SLOs.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in taskloom by you, as defined in the Apache-2.0
license, shall be dual licensed as above, without any additional terms or
conditions.

> Language: [中文 README](README.md) | **English**
