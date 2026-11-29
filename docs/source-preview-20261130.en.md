# 2026-11-30 source preview update

[中文](source-preview-20261130.md) | **English** | [Completion audit](four-area-completion-audit.en.md)

This update targets the early source preview on GitHub `main`. The Rust package
remains `0.2.0-alpha.1`, default features remain `[]`, and core MSRV remains 1.86.
The [prepublication receipt](acceptance/source-preview-20261130.json) records source
checks before committing; it does not assert successful remote publication.
Pin the actual downloaded commit and use `--locked` for reproduction. The existing
[v0.2.0-alpha.1 tag](https://github.com/seriable/taskloom/releases/tag/v0.2.0-alpha.1),
its artifacts and historical receipts retain their original identities.

Changes include encrypted shared SQL browser sessions, generation-bound explicit
refresh, live revocation, cross-instance logout and host-reviewed JWKS updates;
authorized project catalogs and queue/quota overviews; explicit SDK/App/CLI
HNSW/IVFFlat management with revision/OID/definition witnesses and unknown-commit
reconciliation; initial heartbeat scheduling and bounded lease/task diagnostics;
and canonical pinned PostgreSQL image lookup with verified immutable image-ID
execution and four refusal controls. Chinese remains the default documentation
with English navigation. Source authorization, budgets, exact approval and unknown
effect handling retain their contracts.

| Existing validation | Observed scope |
| --- | --- |
| Full regression of 159 production inputs | Windows 623/0/56; complete Linux retest 626/0/56 (passed/failed/ignored); two initial Linux failures retained and unattributed |
| Source9 installation | 726 files, actual Rust1.86 rebuild and 31 installation/offline business steps per platform; explicit trusted toolchains/caches, not empty-OS certification |
| Real Qwen known cases | v3 7/8, v4 8/8; 34 subscription calls in that increment; not a fresh blind or rerun four-framework comparison |
| Local multiuser/replica run | 2 users/2 projects/2 API/4 workers on one machine, one hour, 720/720 once; low-rate offline control, not production inference throughput |
| Rolling and rollback | Same-schema common worker profile; four critical historical SQL full-backup rollback cases; schema1 quota unsupported twice, restored admission closed |
| TCP/capacity | 7/7 controls, 16 healthy tasks once; one separate fault safely stopped with zero successful business completions and zero redispatch |
| ANN | 52/52 bounded controls including 12,001 synthetic 2D points; sparse HNSW misses retained, no high-dimensional or million-point claim |

Each receipt retains its actual source/binary/features/toolchain. Later test probes
were verified separately. This documentation update does not change the 159
production inputs or add real model calls. See [local delivery](framework-local-followup.en.md),
[source installation](clean-source-installation.md) and [validation](validation.en.md).
The private source9 candidate and public main commit have different Git identities;
matching production bytes does not make their full trees or all binaries identical.

From a trusted checkout, inspect its commit before installation:

```console
git rev-parse HEAD
cargo install --path . --locked --features app
taskloom init /absolute/private/taskloom.json
taskloom new my-agent --template business --taskloom-path /absolute/path/to/taskloom
```

Use corresponding absolute Windows paths. The init destination must be a new private
file. Offline mode verifies integration; real models, database, OIDC, indexes and
tools require explicit configuration and authorization. Full template commands are
in the [starter guide](starter-projects.md). Existing state needs a complete backup
and the [compatibility matrix](source-compatibility-matrix.md),
[historical SQL migration](HISTORICAL_SCHEMA_MIGRATION.md) and
[same-schema rolling](same-schema-rolling.md) procedures. Package versions alone
do not establish SQL/session/ANN/source-journal compatibility; unknown effects and
restored admission do not reopen automatically.

On 2026-11-30 the owner deferred independent human review; the 32 private samples
remain unscored, with original denominators/failures/unknowns/not-run retained.
Unseen material requires a separate freeze. Selected real cloud/organization IdP,
production TLS/Kubernetes, physical multi-host and long-term SLO acceptance remain
open. Local Keycloak/kind/HTTP fixtures do not certify them. Historical lease and
first-pass Linux MCP owner failures remain unattributed.

This source update does not publish crates.io/PyPI/npm or create a maintainer signing
identity. CI remains available for automatic regression; local success does not
assert a successful hosted Actions run.
