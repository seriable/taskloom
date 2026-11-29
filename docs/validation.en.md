# Validation results and reproduction

[中文](validation.md) | **English** | [Documentation](README.en.md)

Each result belongs to the source candidate, tools, inputs and environment named
in its receipt. Later documentation changes do not relabel earlier executions.

The [current increment](framework-local-followup.en.md) passed 623 Windows tests
and a complete unchanged-binary Linux retest passed 626, with 56 ignored on each.
The initial Linux command's two lease failures remain unattributed. New test-only
diagnostics passed separately on both platforms; Rust 1.86 checks passed too.
The [new receipt](acceptance/framework-local-followup-20261129.json) keeps all scopes
separate. The table below retains the earlier candidates' results.

The latest [source9 package receipt](acceptance/source-package-local-20261129-v9.json)
also records actual Rust 1.86 rebuilds on Windows/Linux, 31 installation/offline
business steps per platform and verification of all 726 source files, including
the later fixture-helper fix and tests. The source8 receipt remains historical.
The same 159 production inputs also passed [strict public API rustdoc](acceptance/source8-rustdoc-local-20261129-v1.json)
with all features and `-D warnings`; that command did not execute doctests.
An independent [source8 public CLI campaign](acceptance/source8-public-cli-local-20261129-v2.json)
completed 3600.002 seconds with 720/720 jobs once, zero failures, scoped project
catalogs/overviews and all six processes within prior resource bounds. Observed
running/open peaks were one per project; this local offline load is not a production SLO.
Current production inputs also passed a separate same-schema common-profile
worker rolling/rollback run: global 3/3, SQLite/PostgreSQL 13/13 each, actual
old/new Rust1.95 ELFs and unchanged unknown-state/refusal gates. See its
[independent receipt](acceptance/source8-rolling-local-20261129-v1.json).
Current-source historical SQL migration and complete-backup rollback also passed
four critical scenarios after actual Windows Rust1.99 schema1/2/3 rebuilds.
Schema1 quota remains unsupported on both backends and all targets remain closed;
see the [independent receipt](acceptance/source8-history-local-20261129-v1.json).
The current CLI also passed 7/7 TCP/capacity controls after a fresh paired rolling
prerequisite: 16 healthy jobs once and one separate safe stop after actual epoch1→2,
with zero business completions or redispatch for that fault sample. See the
[independent receipt](acceptance/source8-network-local-20261129-v1.json).

| Scope | Recorded result | Reproduction and details |
| --- | --- | --- |
| Windows full Rust regression | 601 passed, 0 failed, 42 ignored | [Follow-up (Chinese)](four-area-followup.md) |
| Linux full Rust regression | Full retest: 604 passed, 0 failed, 42 ignored; initial 2-second timeout retained | [Follow-up (Chinese)](four-area-followup.md) |
| Rust 1.86 | Both-platform all-feature/all-target compilation checks; 64 Linux core-library tests | [Compatibility (Chinese)](source-compatibility-matrix.md) |
| Source-package installation | Actual Windows/Linux Rust 1.86 rebuild and business case, 31 command steps per platform including expected refusal controls | [Installation (Chinese)](clean-source-installation.md) |
| Incremental sources | Update/delete/clear/restore and explicit source-authorization migration | [Source sync (Chinese)](app-source-sync.md) |
| pgvector | Two real TCP controls: precommit disconnect and lost commit confirmation | [pgvector (Chinese)](pgvector.md) |
| Historical migration | Four SQLite/PostgreSQL × schema1/2 critical-state controls; restored admission stays closed | [Migration (Chinese)](HISTORICAL_SCHEMA_MIGRATION.md) |
| Local Kubernetes | 17 application and 6 Helm controls passed | [Reproduction (Chinese)](local-kubernetes-acceptance.md) |
| Local Keycloak | 30 controls passed, 1 not applicable | [Reproduction (Chinese)](local-keycloak-acceptance.md) |
| One-hour local offline run | 720/720 jobs completed once, zero failures, resource growth within prior bounds | [Operations (Chinese)](four-area-operations.md) |

Ignored tests remain separate. Database, container, external-program and human
checks require their documented prerequisites. Local fixtures and finite load
measure the stated integration, state and recovery contracts.

## Model and framework comparisons

The live `qwen3.8-max` campaign passed 28/32 cases across four frameworks using
82 API requests. Failures and exact conditions remain in the
[model compatibility record (Chinese)](model-compatibility.md); the small dataset
does not establish a general ranking.

Under frozen profile v2, the Windows three-framework quality fixture passed 24/24;
fault controls recorded 8 passed, 1 failed, 3 unknown. The later Linux Swiftide/Taskloom
fixture passed 16/16; faults recorded 5 passed, 1 failed, 2 unknown. Platforms,
campaigns and live/fixture results stay separate. See the
[four-category evaluation (Chinese)](rust-four-area-evaluation.md) and
[profile freeze rules (Chinese)](rust-evaluation-profile-v2.md).

## Run local checks

From the repository root, without model credentials:

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-features
cargo doc --locked --no-deps --all-features
```

Use each component's explicit commands for real databases, containers, accounts
or model requests. Independent ratings follow the [human-review process (Chinese)](human-review.md).

## Machine-readable records

These JSON links are intended for download and programmatic inspection:

- [Latest source9 package acceptance JSON](acceptance/source-package-local-20261129-v9.json?raw=1).
- [Earlier source8 package acceptance JSON](acceptance/source-package-local-20261129-v8.json?raw=1).
- [Earlier source7 package acceptance JSON](acceptance/source-package-local-20261129-v7.json?raw=1).
- [Local follow-up JSON](acceptance/four-area-followup-local-20261129.json?raw=1).
- [Linux native comparison JSON](acceptance/rust-evaluation-profile-v2-linux-20261129.json?raw=1).
- [Kubernetes acceptance JSON](acceptance/kubernetes-local-cli-20261129-v1.json?raw=1).

Earlier records remain in the [acceptance directory](acceptance/). Some historical
files are about 9 MB and can exceed GitHub's preview limit; use Raw/Download.
Later passes do not erase or explain earlier failures.

Real cloud identities, organization IdPs, independent review, unseen corpora,
multiple physical hosts and production long-term SLOs need their corresponding
environments. Historical short-lease failures and the initial Linux timeout
remain unattributed.
