# Four-area completion audit

[中文](four-area-completion-audit.md) | **English** | [Roadmap](four-area-roadmap.md)

Audit date: 2026-11-29. Code and the recorded local acceptance work are delivered;
the overall Goal remains incomplete. This audit adds no model calls or test runs.
Each receipt retains its own source, binary, features, platform and failure denominator.
See the [file-bound audit receipt](acceptance/four-area-completion-audit-20261129.json).

| Agreed area | Delivered evidence | Remaining acceptance |
| --- | --- | --- |
| Ecosystem and complete example | Ingestion → retrieval → report → exact approval → one local write; incremental sync/delete/recovery, source authorization migration, pgvector, explicit cloud identity implementation | Selected real cloud/workload identities, organization IdP and production TLS interoperability |
| Onboarding and debugging | Configuration checks, isolated-HOME installation, failure/run comparison, model/tool boundary replay and changed-input branches | Historical failure attribution; replay does not cover arbitrary Rust execution |
| Quality and native comparison | Frozen dev/test sets, four task categories, native adapters for four frameworks and matching fault boundaries; failures/unknown/not-run retained | Independent human review, unseen material and broader real business evaluation; v4 is known-case regression |
| Source delivery and operations | 726-file source9, 31 Rust1.86 installation steps per platform, current-runtime one-hour 720/720, rolling, historical SQL full-backup rollback and TCP/capacity controls | Multiple physical hosts, production long-term SLO, cross-schema hot upgrades and compatibility of additional optional state |

The requested `qwen3.8-max` was already used: v3 passed 7/8, then v4 passed 8/8
after an input-contract revision, with 34 subscription requests in that increment.
Those 34 exclude the earlier 82-request four-framework campaign. Old failures remain.
V4 ran only on Taskloom/Windows and is not a fresh blind comparison; see
[known-case regression](rust-known-regression.en.md). Auditing these records needs no key.

Further acceptance requires:

1. Actual independent reviewers and newly frozen unseen material. The designated private
   packet contains 32 real answers, remains `pending-human-review`, and has zero imports.
   Follow the [human-review procedure](human-review.md); agents cannot supply human ratings.
2. Explicitly selected and authorized real cloud/organization identities, production TLS,
   and target Kubernetes/multi-host environments. Existing authorization covers code and
   local acceptance. Local Keycloak/kind/HTTP fixtures do not certify these environments;
   unrelated ambient credentials and paid provisioning are not implicitly authorized.
3. An agreed topology, workload, duration, failure criteria and SLO for the actual hosts.
   The completed one-hour run is a low-rate offline single-machine control.
4. Attributable failure evidence. Historical 600/700ms, early Linux 2s, Windows session
   Conflict and first-pass Linux MCP owner failures remain unexplained. New diagnostics,
   the heartbeat fix and successful reruns cannot establish their historical causes.
   Capture original logs, source/ELF identity, SQL epoch/clock/expiry and scheduler/stage
   samples on recurrence; see [stability diagnostics](stability-diagnostics.md).

These gates do not require configuring Qwen again. High-dimensional/million-point ANN,
API/SSO rolling and arbitrary optional-state rollback also have no general guarantee;
see the [compatibility matrix](source-compatibility-matrix.md). GitHub/registry publication
requires a separate explicit instruction and is outside this Goal's completion criteria.

Evidence and reproduction commands are in the [local delivery](framework-local-followup.en.md),
[four-area delivery](four-area-delivery.md), [follow-up](four-area-followup.md),
[source installation](clean-source-installation.md), [operations](four-area-operations.md),
[rolling](same-schema-rolling.md), [historical migration](HISTORICAL_SCHEMA_MIGRATION.md),
and [TCP/capacity](network-capacity-drills.md) guides.

This page and its receipt are post-freeze sidecars; neither changes source9 or old receipts.
