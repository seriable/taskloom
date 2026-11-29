# Validation results and reproduction

[中文](validation.md) | **English** | [Documentation](README.en.md)

Each result belongs to the source candidate, tools, inputs and environment named
in its receipt. Later documentation changes do not relabel earlier executions.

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

- [Source-package acceptance JSON](acceptance/source-package-local-20261129-v7.json?raw=1).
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
