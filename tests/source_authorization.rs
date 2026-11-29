#![cfg(feature = "app")]
use serde_json::{json, Value};
use taskloom::runtime::app::retrieval::{
    migrate_source_authorization, source_sync_status, sync_sources, LocalSourceGrant,
    SourceAuthorizationPlan, SourceSyncManifest,
};
use taskloom::runtime::{app::*, rag::*};

fn manifest(path: &std::path::Path) -> SourceSyncManifest {
    SourceSyncManifest {
        version: 1,
        update_index: false,
        sources: vec![LocalSourceGrant {
            id: "owned".into(),
            title: "Original".into(),
            path: path.to_owned(),
            delete_when_missing: false,
        }],
    }
}
async fn plan(
    cfg: &AppConfig,
    previous: SourceSyncManifest,
    new: SourceSyncManifest,
) -> SourceAuthorizationPlan {
    let status = source_sync_status(cfg).await.unwrap();
    SourceAuthorizationPlan {
        version: 1,
        expected_journal_binding: status["journal_binding"].as_str().unwrap().into(),
        expected_corpus_revision: status["corpus_revision"].as_u64().unwrap(),
        previous_manifest: previous,
        new_manifest: new,
        retain_revoked_documents: true,
        note: "Reviewed exact replacement grants; retained documents become manual".into(),
    }
}

#[tokio::test]
async fn changed_grants_revoke_last_source_keep_documents_and_do_not_read_new_paths() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = AppConfig {
        state_dir: dir.path().join("state"),
        ..Default::default()
    };
    let source = dir.path().join("owned.md");
    std::fs::write(&source, "Original granted contents.").unwrap();
    let old = manifest(&source);
    sync_sources(&cfg, &old).await.unwrap();
    let corpus = FileCorpusStore::new(cfg.state_dir.join("knowledge"));
    let before = corpus.snapshot().await.unwrap();
    let mut new = old.clone();
    new.sources[0].title = "Reviewed replacement".into();
    new.sources[0].path = dir.path().join("new-path-not-created.md");
    let replacement = plan(&cfg, old.clone(), new.clone()).await;
    assert!(sync_sources(&cfg, &new).await.is_err());
    let migrated = migrate_source_authorization(&cfg, &replacement)
        .await
        .unwrap();
    assert_eq!(migrated["source_reads"], 0);
    assert_eq!(migrated["model_calls"], 0);
    assert_eq!(
        serde_json::to_value(corpus.snapshot().await.unwrap()).unwrap(),
        serde_json::to_value(&before).unwrap()
    );
    assert!(
        migrate_source_authorization(&cfg, &replacement)
            .await
            .is_err(),
        "stale plan is never reapplied"
    );
    assert!(
        sync_sources(&cfg, &old).await.is_err(),
        "old watcher loses its manifest authority"
    );
    assert!(
        sync_sources(&cfg, &new).await.is_err(),
        "new grants do not fake readable source files"
    );
    let empty = SourceSyncManifest {
        version: 1,
        sources: vec![],
        update_index: false,
    };
    let revoke = plan(&cfg, new, empty.clone()).await;
    let receipt = migrate_source_authorization(&cfg, &revoke).await.unwrap();
    assert_eq!(receipt["revoked_sources"], 1);
    assert_eq!(receipt["revoked_documents_retained"], true);
    assert_eq!(
        sync_sources(&cfg, &empty).await.unwrap()["owned_sources"],
        0
    );
    assert_eq!(
        serde_json::to_value(corpus.snapshot().await.unwrap()).unwrap(),
        serde_json::to_value(before).unwrap()
    );
    // A re-added grant cannot silently adopt data deliberately made manual.
    let readopt = plan(&cfg, empty, old).await;
    assert!(migrate_source_authorization(&cfg, &readopt).await.is_err());
    assert_eq!(
        source_sync_status(&cfg).await.unwrap()["authorization_changes"],
        2
    );
}

#[tokio::test]
async fn stale_revision_pending_and_copied_dataset_cannot_migrate_authorization() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = AppConfig {
        state_dir: dir.path().join("state"),
        ..Default::default()
    };
    let source = dir.path().join("owned.md");
    std::fs::write(&source, "Original contents.").unwrap();
    let old = manifest(&source);
    sync_sources(&cfg, &old).await.unwrap();
    let mut new = old.clone();
    new.sources[0].title = "Changed".into();
    let reviewed = plan(&cfg, old, new).await;
    let journal = cfg.state_dir.join("retrieval/sources.json");
    let original = std::fs::read(&journal).unwrap();
    let mut missing_ack = serde_json::from_slice::<Value>(&original).unwrap();
    missing_ack["complete"] = json!(false);
    std::fs::write(&journal, serde_json::to_vec(&missing_ack).unwrap()).unwrap();
    assert!(migrate_source_authorization(&cfg, &reviewed).await.is_err());
    assert_eq!(
        serde_json::from_slice::<Value>(&std::fs::read(&journal).unwrap()).unwrap(),
        missing_ack
    );
    std::fs::write(&journal, &original).unwrap();
    let mut stale = reviewed.clone();
    stale.expected_corpus_revision += 1;
    assert!(migrate_source_authorization(&cfg, &stale).await.is_err());
    assert_eq!(std::fs::read(&journal).unwrap(), original);
    let other = AppConfig {
        state_dir: dir.path().join("other"),
        ..Default::default()
    };
    std::fs::create_dir_all(other.state_dir.join("retrieval")).unwrap();
    std::fs::write(other.state_dir.join("retrieval/sources.json"), &original).unwrap();
    assert!(
        migrate_source_authorization(&other, &reviewed)
            .await
            .is_err(),
        "same bytes do not grant another dataset authority"
    );
    let mut invalid = reviewed.clone();
    invalid.retain_revoked_documents = false;
    assert!(migrate_source_authorization(&cfg, &invalid).await.is_err());
    migrate_source_authorization(&cfg, &reviewed).await.unwrap();
}

#[tokio::test]
async fn independent_cli_processes_inspect_and_revoke_with_model_credentials_absent() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = AppConfig {
        state_dir: dir.path().join("state"),
        ..Default::default()
    };
    cfg.provider = AppProvider::Openai {
        base_url: "http://127.0.0.1:9/v1".into(),
        key_env: format!("TASKLOOM_SOURCE_COLD_{}", uuid::Uuid::new_v4().simple()),
        namespace: "unused".into(),
    };
    let source = dir.path().join("owned.md");
    std::fs::write(&source, "Original contents.").unwrap();
    let old = manifest(&source);
    sync_sources(&cfg, &old).await.unwrap();
    let empty = SourceSyncManifest {
        version: 1,
        sources: vec![],
        update_index: false,
    };
    let reviewed = plan(&cfg, old, empty).await;
    std::fs::remove_file(&source).unwrap();
    let config = dir.path().join("app.json");
    let plan_file = dir.path().join("migration.json");
    std::fs::write(&config, serde_json::to_vec(&cfg).unwrap()).unwrap();
    std::fs::write(&plan_file, serde_json::to_vec(&reviewed).unwrap()).unwrap();
    let invoke = |args: &[&std::ffi::OsStr]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_taskloom"))
            .arg("--config")
            .arg(&config)
            .args(args)
            .output()
            .unwrap()
    };
    let before = invoke(&["sources-status".as_ref()]);
    assert!(
        before.status.success(),
        "{}",
        String::from_utf8_lossy(&before.stderr)
    );
    let migrated = invoke(&["sources-migrate".as_ref(), plan_file.as_os_str()]);
    assert!(
        migrated.status.success(),
        "{}",
        String::from_utf8_lossy(&migrated.stderr)
    );
    let after = invoke(&["sources-status".as_ref()]);
    assert!(after.status.success());
    let after: Value = serde_json::from_slice(&after.stdout).unwrap();
    assert_eq!(after["owned_sources"], 0);
    assert_eq!(after["authorization_changes"], 1);
    assert_eq!(after["model_calls"], 0);
    assert!(
        !String::from_utf8_lossy(&serde_json::to_vec(&after).unwrap())
            .contains("Original contents")
    );
    assert!(
        !invoke(&["sources-migrate".as_ref(), plan_file.as_os_str()])
            .status
            .success()
    );
}

#[tokio::test]
async fn authorization_audit_is_bounded_without_truncating_prior_reviews() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = AppConfig {
        state_dir: dir.path().join("state"),
        ..Default::default()
    };
    let source = dir.path().join("owned.md");
    std::fs::write(&source, "Original contents.").unwrap();
    let mut active = manifest(&source);
    sync_sources(&cfg, &active).await.unwrap();
    for index in 0..64 {
        let mut next = active.clone();
        next.sources[0].title = format!("Review {index}");
        let reviewed = plan(&cfg, active, next.clone()).await;
        migrate_source_authorization(&cfg, &reviewed).await.unwrap();
        active = next;
    }
    let path = cfg.state_dir.join("retrieval/sources.json");
    let preserved = std::fs::read(&path).unwrap();
    let mut next = active.clone();
    next.sources.clear();
    let reviewed = plan(&cfg, active, next).await;
    assert!(migrate_source_authorization(&cfg, &reviewed)
        .await
        .unwrap_err()
        .to_string()
        .contains("audit full"));
    assert_eq!(std::fs::read(path).unwrap(), preserved);
    assert_eq!(
        source_sync_status(&cfg).await.unwrap()["authorization_changes"],
        64
    );
}

#[cfg(feature = "database")]
mod sql_backend {
    use super::*;
    use axum::{extract::State, response::IntoResponse, routing::post as axum_post, Json, Router};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use taskloom::runtime::database::{DatabaseNamespace, DatabaseOptions, SqlDatabase};

    struct Fixture {
        cfg: AppConfig,
        db: SqlDatabase,
        namespace: DatabaseNamespace,
        dir: tempfile::TempDir,
        url_environment: String,
        database_cleanup: Option<(sqlx::PgPool, String)>,
    }
    impl Fixture {
        async fn create(postgres: bool) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let identity = uuid::Uuid::new_v4().simple().to_string();
            let (url, database_cleanup) = if postgres {
                // The caller explicitly supplies an owned loopback fixture.
                // Create/migrate only a fresh UUID database, never its original
                // shared schema, and never print the private connection URL.
                let supplied = std::env::var("TASKLOOM_TEST_POSTGRES_URL")
                    .expect("explicitly owned PostgreSQL fixture required");
                let mut parsed =
                    reqwest::Url::parse(&supplied).expect("valid owned fixture URL required");
                assert!(
                    matches!(parsed.host_str(), Some("127.0.0.1") | Some("localhost")),
                    "this control requires an owned loopback database"
                );
                let administrator = sqlx::PgPool::connect(&supplied)
                    .await
                    .unwrap_or_else(|_| panic!("owned fixture administrator connection failed"));
                let name = format!("taskloom_source_auth_{identity}");
                assert!(name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'));
                sqlx::query(&format!("CREATE DATABASE {name}"))
                    .execute(&administrator)
                    .await
                    .expect("create owned UUID database");
                parsed.set_path(&format!("/{name}"));
                (parsed.to_string(), Some((administrator, name)))
            } else {
                (
                    SqlDatabase::sqlite_url(dir.path().join("source-authorization.sqlite"))
                        .unwrap(),
                    None,
                )
            };
            let url_environment = format!("TASKLOOM_SOURCE_AUTH_DATABASE_{identity}");
            std::env::set_var(&url_environment, &url);
            let db = SqlDatabase::connect(&url, DatabaseOptions::default())
                .await
                .unwrap();
            db.migrate().await.unwrap();
            let tenant = "source-auth";
            let project = format!("scope_{identity}");
            let cfg = AppConfig {
                state_dir: dir.path().join("unused-local-state"),
                database: Some(AppDatabase {
                    url_env: url_environment.clone(),
                    tenant: tenant.into(),
                    project: project.clone(),
                    max_connections: 4,
                    max_record_bytes: 64 * 1024 * 1024,
                    lease_ms: 10_000,
                }),
                provider: AppProvider::Openai {
                    base_url: "http://127.0.0.1:9/v1".into(),
                    key_env: format!("TASKLOOM_SOURCE_AUTH_ABSENT_{identity}"),
                    namespace: "not-dispatched".into(),
                },
                ..Default::default()
            };
            Self {
                cfg,
                db,
                namespace: DatabaseNamespace::new(tenant, &project).unwrap(),
                dir,
                url_environment,
                database_cleanup,
            }
        }
        async fn close(self) {
            self.db.close().await;
            std::env::remove_var(self.url_environment);
            if let Some((administrator, name)) = self.database_cleanup {
                assert!(name.starts_with("taskloom_source_auth_") && name.len() == 53);
                sqlx::query(&format!("DROP DATABASE {name}"))
                    .execute(&administrator)
                    .await
                    .expect("remove only this test-owned UUID database");
                administrator.close().await;
            }
        }
    }

    async fn embedding(
        State(calls): State<Arc<AtomicUsize>>,
        Json(body): Json<Value>,
    ) -> axum::response::Response {
        let request = calls.fetch_add(1, Ordering::SeqCst);
        if request > 0 {
            return axum::http::StatusCode::BAD_GATEWAY.into_response();
        }
        let vectors = body["input"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(i, _)| json!({"index":i,"embedding":[1.0,0.5]}))
            .collect::<Vec<_>>();
        Json(json!({"data":vectors,"usage":{"prompt_tokens":3,"total_tokens":3}})).into_response()
    }

    async fn exercise(postgres: bool) {
        let mut fixture = Fixture::create(postgres).await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        let server = tokio::spawn(async move {
            axum::serve(
                listener,
                Router::new()
                    .route("/v1/embeddings", axum_post(embedding))
                    .with_state(counted),
            )
            .await
            .unwrap();
        });
        let embedding_key = format!(
            "TASKLOOM_SOURCE_AUTH_EMBEDDING_{}",
            uuid::Uuid::new_v4().simple()
        );
        std::env::set_var(&embedding_key, "loopback-only-test-token");
        fixture.cfg.retrieval.incremental_index = true;
        fixture.cfg.retrieval.embedding = Some(AppEmbedding {
            provider: AppProvider::Openai {
                base_url: endpoint,
                key_env: embedding_key.clone(),
                namespace: "sql-source-control-only".into(),
            },
            model: "fixture-embedding".into(),
            currency: "CNY".into(),
            input_micros_per_million_tokens: 1_000_000,
            max_request_cost_micros: 10,
            max_total_cost_micros: 1000,
            max_input_bytes: 4096,
            timeout_ms: 1000,
        });
        let cfg = &fixture.cfg;
        let objects = fixture.db.objects(fixture.namespace.clone());
        let corpus = fixture.db.corpus(fixture.namespace.clone());
        let source = fixture.dir.path().join("owned.md");
        std::fs::write(&source, "Original source corpus text.").unwrap();
        let old = manifest(&source);
        sync_sources(cfg, &old).await.unwrap();
        let original_snapshot = serde_json::to_value(corpus.snapshot().await.unwrap()).unwrap();
        let original_journal = objects
            .load::<Value>("local-source-sync")
            .await
            .unwrap()
            .unwrap();

        // A pending source plan cannot be converted into changed authority.
        let mut pending = original_journal.clone();
        pending["complete"] = json!(false);
        let injected = pending.clone();
        objects
            .modify("local-source-sync", Value::Null, move |state| {
                *state = injected;
                Ok(())
            })
            .await
            .unwrap();
        let mut first = old.clone();
        first.sources[0].title = "First review".into();
        let rejected = plan(cfg, old.clone(), first.clone()).await;
        assert!(migrate_source_authorization(cfg, &rejected)
            .await
            .unwrap_err()
            .to_string()
            .contains("unfinished source mutation"));
        assert_eq!(
            objects
                .load::<Value>("local-source-sync")
                .await
                .unwrap()
                .unwrap(),
            pending
        );
        let restored = original_journal.clone();
        objects
            .modify("local-source-sync", Value::Null, move |state| {
                *state = restored;
                Ok(())
            })
            .await
            .unwrap();

        let status = source_sync_status(cfg).await.unwrap();
        let index_status = taskloom::runtime::app::retrieval::index_status(cfg)
            .await
            .unwrap();
        taskloom::runtime::app::retrieval::build_index(
            cfg,
            status["corpus_revision"].as_u64().unwrap(),
            index_status["configuration_binding"].as_str().unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let known_spend = objects
            .load::<Value>("embedding-spend")
            .await
            .unwrap()
            .unwrap();
        let known_index = objects
            .load::<Value>("embedding-index")
            .await
            .unwrap()
            .unwrap();

        // Two reviewed plans race for one SQL journal: exactly one wins.
        let mut second = old.clone();
        second.sources[0].title = "Second review".into();
        let first_plan = plan(cfg, old.clone(), first.clone()).await;
        let second_plan = plan(cfg, old.clone(), second.clone()).await;
        let (a, b) = tokio::join!(
            migrate_source_authorization(cfg, &first_plan),
            migrate_source_authorization(cfg, &second_plan)
        );
        assert_ne!(
            a.is_ok(),
            b.is_ok(),
            "same-journal concurrent plans must not both commit"
        );
        let mut active = if a.is_ok() { first } else { second };
        assert_eq!(
            source_sync_status(cfg).await.unwrap()["authorization_changes"],
            1
        );
        assert!(
            sync_sources(cfg, &old).await.is_err(),
            "old watcher must lose its grant binding"
        );
        assert_eq!(
            serde_json::to_value(corpus.snapshot().await.unwrap()).unwrap(),
            original_snapshot
        );
        assert_eq!(
            objects
                .load::<Value>("embedding-spend")
                .await
                .unwrap()
                .unwrap(),
            known_spend
        );
        assert_eq!(
            objects
                .load::<Value>("embedding-index")
                .await
                .unwrap()
                .unwrap(),
            known_index
        );

        // Copy the exact journal into a genuinely different SQL dataset,
        // preserving tenant/project: the dataset UUID must still reject it.
        let mut other = Fixture::create(postgres).await;
        other.cfg.database.as_mut().unwrap().tenant = cfg.database.as_ref().unwrap().tenant.clone();
        other.cfg.database.as_mut().unwrap().project =
            cfg.database.as_ref().unwrap().project.clone();
        other.namespace = fixture.namespace.clone();
        assert_ne!(
            other.db.identity().await.unwrap(),
            fixture.db.identity().await.unwrap()
        );
        let copied = objects
            .load::<Value>("local-source-sync")
            .await
            .unwrap()
            .unwrap();
        let other_objects = other.db.objects(other.namespace.clone());
        let copied_value = copied.clone();
        other_objects
            .modify("local-source-sync", Value::Null, move |state| {
                *state = copied_value;
                Ok(())
            })
            .await
            .unwrap();
        let mut changed = active.clone();
        changed.sources[0].title = "Cross-dataset attempt".into();
        let original_plan = plan(cfg, active.clone(), changed).await;
        assert!(migrate_source_authorization(&other.cfg, &original_plan)
            .await
            .unwrap_err()
            .to_string()
            .contains("dataset changed"));
        assert_eq!(
            other_objects
                .load::<Value>("local-source-sync")
                .await
                .unwrap()
                .unwrap(),
            copied
        );
        other.close().await;

        // A newly reviewed path need not exist: migration must not read it.
        let mut next = active.clone();
        next.sources[0].path = fixture.dir.path().join("not-yet-created.md");
        let change = plan(cfg, active.clone(), next.clone()).await;
        migrate_source_authorization(cfg, &change).await.unwrap();
        assert!(!next.sources[0].path.exists());
        assert!(sync_sources(cfg, &active).await.is_err());
        active = next;
        std::fs::write(
            &active.sources[0].path,
            "Updated source corpus text requiring a paid changed-chunk attempt.",
        )
        .unwrap();
        sync_sources(cfg, &active).await.unwrap();
        let status = taskloom::runtime::app::retrieval::index_status(cfg)
            .await
            .unwrap();
        assert!(taskloom::runtime::app::retrieval::update_index(
            cfg,
            status["corpus_revision"].as_u64().unwrap(),
            status["configuration_binding"].as_str().unwrap()
        )
        .await
        .is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        let failed = taskloom::runtime::app::retrieval::index_status(cfg)
            .await
            .unwrap();
        assert!(!failed["pending_update"].is_null());
        assert_eq!(failed["embedding_spend"]["reserved_or_unknown_micros"], 10);
        let protected_journal = objects
            .load::<Value>("local-source-sync")
            .await
            .unwrap()
            .unwrap();
        let protected_index = objects
            .load::<Value>("embedding-index")
            .await
            .unwrap()
            .unwrap();
        let protected_spend = objects
            .load::<Value>("embedding-spend")
            .await
            .unwrap()
            .unwrap();
        let empty = SourceSyncManifest {
            version: 1,
            sources: vec![],
            update_index: false,
        };
        let revoke = plan(cfg, active.clone(), empty.clone()).await;
        assert!(migrate_source_authorization(cfg, &revoke)
            .await
            .unwrap_err()
            .to_string()
            .contains("unknown incremental"));
        assert_eq!(
            objects
                .load::<Value>("local-source-sync")
                .await
                .unwrap()
                .unwrap(),
            protected_journal
        );
        assert_eq!(
            objects
                .load::<Value>("embedding-index")
                .await
                .unwrap()
                .unwrap(),
            protected_index
        );
        assert_eq!(
            objects
                .load::<Value>("embedding-spend")
                .await
                .unwrap()
                .unwrap(),
            protected_spend
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        // A separate exact operator disposition abandons adoption, retaining
        // its unknown charge. Revocation never performs that disposition.
        taskloom::runtime::app::retrieval::abandon_update(
            cfg,
            failed["corpus_revision"].as_u64().unwrap(),
            failed["pending_update_binding"].as_str().unwrap(),
            "Test operator reviewed failed loopback attempt; not adopting result, cost retained",
        )
        .await
        .unwrap();
        let before_revoke = serde_json::to_value(corpus.snapshot().await.unwrap()).unwrap();
        migrate_source_authorization(cfg, &revoke).await.unwrap();
        assert_eq!(sync_sources(cfg, &empty).await.unwrap()["owned_sources"], 0);
        assert_eq!(
            serde_json::to_value(corpus.snapshot().await.unwrap()).unwrap(),
            before_revoke
        );
        assert_eq!(
            objects
                .load::<Value>("embedding-spend")
                .await
                .unwrap()
                .unwrap(),
            protected_spend
        );
        let readopt = plan(cfg, empty.clone(), active).await;
        assert!(
            migrate_source_authorization(cfg, &readopt).await.is_err(),
            "revoked documents are manual and cannot be silently readopted"
        );

        // Adding a truly absent ID is allowed, with zero reading/embedding.
        let mut active = manifest(&fixture.dir.path().join("fresh-path-absent.md"));
        active.sources[0].id = "fresh-unowned-absent".into();
        migrate_source_authorization(cfg, &plan(cfg, empty, active.clone()).await)
            .await
            .unwrap();
        let mut count = source_sync_status(cfg).await.unwrap()["authorization_changes"]
            .as_u64()
            .unwrap();
        while count < 64 {
            let mut next = active.clone();
            next.sources[0].title = format!("Bounded SQL review {count}");
            migrate_source_authorization(cfg, &plan(cfg, active, next.clone()).await)
                .await
                .unwrap();
            active = next;
            count += 1;
        }
        let full = objects
            .load::<Value>("local-source-sync")
            .await
            .unwrap()
            .unwrap();
        let empty = SourceSyncManifest {
            version: 1,
            sources: vec![],
            update_index: false,
        };
        assert!(
            migrate_source_authorization(cfg, &plan(cfg, active, empty).await)
                .await
                .unwrap_err()
                .to_string()
                .contains("audit full")
        );
        assert_eq!(
            objects
                .load::<Value>("local-source-sync")
                .await
                .unwrap()
                .unwrap(),
            full,
            "capacity must never truncate or replace the 64 prior reviews"
        );
        assert_eq!(
            objects
                .load::<Value>("embedding-spend")
                .await
                .unwrap()
                .unwrap(),
            protected_spend
        );
        assert_eq!(
            calls.load(Ordering::SeqCst),
            2,
            "no migration/status/watch rejection may create a new HTTP attempt"
        );
        assert!(
            !cfg.state_dir.exists(),
            "SQL storage must not fall back to local file state"
        );
        server.abort();
        std::env::remove_var(embedding_key);
        fixture.close().await;
    }

    #[tokio::test]
    async fn sqlite_authorization_race_scope_unknown_spend_revoke_and_bounded_audit() {
        exercise(false).await;
    }

    #[tokio::test]
    #[ignore = "requires explicitly owned loopback PostgreSQL TASKLOOM_TEST_POSTGRES_URL with permission to create/drop fresh UUID databases; never touches original schema"]
    async fn postgres_authorization_race_scope_unknown_spend_revoke_and_bounded_audit() {
        exercise(true).await;
    }
}
