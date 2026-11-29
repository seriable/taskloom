# Current implementation and local acceptance

[中文](framework-local-followup.md) | **English** | [Documentation](README.en.md)

This increment delivers bounded local implementations, with failures and limits
retained. It does not close the whole Goal or certify production parity. See the
[source-bound receipt](acceptance/framework-local-followup-20261129.json).

Delivered: an initial heartbeat scheduling fix and safe bounded diagnostics;
encrypted shared SQL browser sessions, explicit refresh and approved-key CAS;
explicit HNSW/IVFFlat management and retrieval; an authenticated project catalog
and operational overview. Existing per-project permissions remain authoritative.
There is no new global identity-administration write API.

The [known-case model regression](rust-known-regression.en.md) now exposes task
facts and output requirements without gold labels. Taskloom v4 passed 8/8 real
Qwen cases with 17 requests. v3's 7/8 and the sealed v2 results remain unchanged;
only Taskloom was rerun under v4, so this is not a framework ranking.

| Acceptance | Actual result |
| --- | --- |
| Windows all-feature/all-target suite | 623 passed, 0 failed, 56 ignored |
| First Linux full command | 267 passed, 2 failed, 5 ignored; later targets initially not run |
| Linux follow-up | Both failed cases passed separately under the original ELF; remaining targets added 357 passes, zero failures, 51 ignored |
| One complete Linux retest | 626 passed, 0 failed, 56 ignored; 105 executables unchanged |
| Minimal core | 67 passes in each recorded Windows/Linux scope |
| Rust 1.86 | Both-platform all-feature/all-target checks; later MCP control compiled separately on both platforms |
| New test-only MCP diagnostics | Both platforms: 5 passed, 0 failed, 2 ignored; safe Linux record accepted |
| Browser auth | Default login 3, OIDC 6, shared SQLite 10 and PostgreSQL 5 passes |
| ANN integration | 52/52 across SDK, App, hybrid and retrieval controls; includes synthetic 2D 12,001-point SDK/App paths |
| Project catalog | Real SQLite/PostgreSQL one each; six page-control groups |
| source8 source package | Actual Rust 1.86 rebuild on Windows/Linux, 31 installation/business commands each; all 718 source files verified |
| Strict public API documentation | All-feature rustdoc with `-D warnings` passed against the same 159 production inputs; [receipt](acceptance/source8-rustdoc-local-20261129-v1.json); doctests not executed by this command |
| source8 public CLI one-hour run | 3600.002 seconds, 720/720 jobs completed once, zero failures; scoped catalogs/overviews and six-process resource bounds passed; [receipt](acceptance/source8-public-cli-local-20261129-v2.json) |
| Current-runtime worker rolling/rollback | Actual old/new Rust1.95 ELFs; global 3/3 and SQLite/PostgreSQL 13/13 each, 26 known local fixture requests; [receipt](acceptance/source8-rolling-local-20261129-v1.json) |
| Current production inputs: historical SQL migration/backup rollback | Windows Rust1.99 rebuilt schema1/2/3; 52 commands and four critical scenarios passed; two schema1 quota gates remain unsupported, all admission closed; [receipt](acceptance/source8-history-local-20261129-v1.json) |
| Current CLI: TCP/capacity controls | Fresh paired rolling prerequisite, then 7/7 controls; 16 healthy jobs once, one separate safe-stop sample with zero business completions or redispatch; four image-admission refusals passed; [receipt](acceptance/source8-network-local-20261129-v1.json) |
| Latest source9 whole package | 726 files including the helper fix, negative tests and CI check; actual Windows/Linux Rust1.86 rebuilds, 31 installation/business steps each; [receipt](acceptance/source-package-local-20261129-v9.json) |

The first Linux MCP failures remain unattributed. Later identical-ELF passes
cannot identify their cause. Earlier short-lease/deadline failures and one
Windows session Conflict remain open too. The new bounded test probe preserves
the original panic, TTL and assertions; it does not modify production code.
Full suites bind 159 unchanged production inputs, while later test-only changes
have separate acceptance. Ignored tests are never promoted to passed.

The [source8 installation receipt](acceptance/source-package-local-20261129-v8.json)
binds private candidate `d52acc83df9822db4529395f01419957513c97c9`, whose 159
production inputs match the full-suite snapshot. Both platforms verified an
evidence report, exact approval, one local business write, refusal controls and
zero-dispatch cold replay. Installed toolchains and explicit caches were reused;
this is neither an empty-machine nor a real-model acceptance. The receipt and
later operational sidecars are outside the archive. The private commit is not
an upstream publication or a verified maintainer signature.

The new one-hour run used `taskloom service-serve`, two users/projects/API replicas
and four workers. p95 was 65.992ms; observed running/open peaks were one per
project, so this was low local offline load rather than saturation or production
SLO evidence. The earlier PostgreSQL startup setup failure remains separate with
zero dispatched jobs. Static `init` inherited the controller environment; the
contract's environment-filter flag applies to the business CLI/API/worker children,
not whole-process credential isolation or an OS network sandbox.

The independent worker rehearsal preserves schema3, actual computed bindings,
SIGINT/SIGTERM drain and cold unknown state. It covers the shared zero-price,
no-tool text profile, not API/browser/SSO control-plane rolling or arbitrary
optional-feature interoperability. Actual builds use the captured regression
source; its 159 production inputs match source8. A separate current-source
historical SQL migration/complete-backup rollback run passed four critical
scenarios, with schema1 quota unsupported on both backends and all targets closed.
Older migration, DR, Kubernetes and Keycloak results retain their original identities;
these runs do not certify every optional state format.

The new TCP run observed actual epoch1→2 and preserved unknown budget; the failed
business task was safely stopped, not counted as a seventeenth successful job.
All 16 healthy latency samples remain, with end-to-end p95 8418ms including SQL,
controlled gates and tooling transport. Fixture lookup now uses the canonical
repository reference, retains the exact RepoDigest guard and runs the verified
immutable image ID. Four negative stdlib controls and the real positive flow passed.
This Python helper revision is outside the older source8 archive; all 159 production
inputs remain unchanged. No global Docker configuration was changed.

The later source9 archive now includes this helper revision, four negative tests
and their existing-CI check. Candidate `eff26b652c7bbc8378b34a4fcc44a8aa937483fc`
passed actual Rust1.86 installation on Windows/Linux, verifying all 726 files.
Its 159 production inputs match earlier regressions and operational components,
whose separate features, compilers and executable identities are retained.

Still open: organization IdPs, real cloud identities/TLS, independent human and
unseen-data quality evaluation, multiple physical hosts and production SLOs.
The 12,001-point fixture is two-dimensional; the 4M-value/file limits remain,
and a sparse HNSW recall miss is retained. No exact-recall, million-point or
100k high-dimensional capacity guarantee is made. See
[ANN details (Chinese)](pgvector.md) and the
[cross-project console](project-console.en.md).

This increment has not been pushed to GitHub or a registry. The source9 package
and both-platform installation receipts are local. Earlier Kubernetes, Keycloak
rolling/rollback and one-hour results retain their original source identity;
the new source8 one-hour run has its own receipt.
The owned PostgreSQL fixture was restored to its prior stopped state, diagnostic
data retained, and Linux cache images unmounted. No unrelated cache was deleted.
