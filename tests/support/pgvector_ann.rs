//! ANN protocol/control fixtures, not a learned-model or capacity benchmark.
use super::*;

fn hnsw() -> PgvectorAnnConfig {
    PgvectorAnnConfig::Hnsw {
        metric: PgvectorAnnMetric::Cosine,
        m: 16,
        ef_construction: 64,
        ef_search: 40,
    }
}
async fn inspected(config: &AppConfig) -> PgvectorAnnInspection {
    serde_json::from_value(
        retrieval::pgvector_ann_status(config).await.unwrap()["inspection"].clone(),
    )
    .unwrap()
}
fn change(expected: PgvectorAnnInspection, operation: PgvectorAnnOperation) -> PgvectorAnnChange {
    PgvectorAnnChange {
        request_id: uuid::Uuid::new_v4().simple().to_string(),
        operation,
        index: expected.index.clone(),
        expected,
    }
}
fn cli(fixture: &Fixture, command: &str, input: Option<&impl serde::Serialize>) -> Value {
    let config = fixture.dir.path().join("ann-cli-config.json");
    std::fs::write(&config, serde_json::to_vec(&fixture.config).unwrap()).unwrap();
    let mut process = std::process::Command::new(env!("CARGO_BIN_EXE_taskloom"));
    process.arg("--config").arg(&config).arg(command);
    if let Some(input) = input {
        let file = fixture.dir.path().join("ann-cli-input.json");
        std::fs::write(&file, serde_json::to_vec(input).unwrap()).unwrap();
        process.arg(file);
    }
    let output = process.output().unwrap();
    if !output.status.success() {
        std::fs::write(
            fixture.dir.path().join("ann-cli-private-error.log"),
            output.stderr,
        )
        .unwrap();
        panic!("ANN CLI failed; inspect private fixture evidence");
    }
    serde_json::from_slice(&output.stdout).unwrap()
}
#[tokio::test]
async fn ann_configuration_is_identity_bound_and_index_status_remains_cold() {
    let mut fixture = setup().await;
    let before = retrieval::index_status(&fixture.config).await.unwrap();
    assert!(
        serde_json::to_value(fixture.config.retrieval.pgvector.as_ref().unwrap())
            .unwrap()
            .get("ann")
            .is_none()
    );
    fixture.config.retrieval.pgvector.as_mut().unwrap().ann = Some(hnsw());
    fixture.config.retrieval.pgvector.as_mut().unwrap().url_env =
        format!("TASKLOOM_MISSING_ANN_{}", uuid::Uuid::new_v4().simple());
    let after = retrieval::index_status(&fixture.config).await.unwrap();
    assert_ne!(
        before["configuration_binding"],
        after["configuration_binding"]
    );
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 0);
    assert!(!fixture
        .dir
        .path()
        .join("retrieval/pgvector-ann-management.json")
        .exists());
}

#[tokio::test]
#[ignore = "owned PostgreSQL16+vector: actual HNSW/IVFFlat HTTP retrieval, file and protected SQL management intents"]
async fn app_ann_hnsw_ivfflat_http_and_sql_intents_are_real() {
    use taskloom::runtime::database::{DatabaseNamespace, DatabaseOptions, SqlDatabase};
    for (policy, sql_mode) in [
        (hnsw(), false),
        (
            PgvectorAnnConfig::Ivfflat {
                metric: PgvectorAnnMetric::Cosine,
                lists: 1,
                probes: 1,
            },
            false,
        ),
        (hnsw(), true),
        (
            PgvectorAnnConfig::Ivfflat {
                metric: PgvectorAnnMetric::Cosine,
                lists: 1,
                probes: 1,
            },
            true,
        ),
    ] {
        let mut fixture = setup().await;
        fixture.config.retrieval.pgvector.as_mut().unwrap().ann = Some(policy);
        let sql = if sql_mode {
            let database = AppDatabase {
                url_env: "TASKLOOM_TEST_PGVECTOR_URL".into(),
                tenant: "ann-fixture".into(),
                project: uuid::Uuid::new_v4().simple().to_string(),
                max_connections: 4,
                max_record_bytes: 64 * 1024 * 1024,
                lease_ms: 10000,
            };
            database.migrate().await.unwrap();
            fixture.config.database = Some(database.clone());
            let stores = AppStores::open(&fixture.config).await.unwrap();
            ingest(
                &stores.corpus,
                Document {
                    id: "policy".into(),
                    title: "Recovery policy".into(),
                    source: "fixture:policy".into(),
                    text: "Interrupted writes require reconciliation.".into(),
                    metadata: Default::default(),
                },
                &WindowChunker::default(),
                Some(0),
            )
            .await
            .unwrap();
            stores.close().await;
            let db = SqlDatabase::connect(
                &std::env::var(&database.url_env).unwrap(),
                DatabaseOptions::default(),
            )
            .await
            .unwrap();
            Some((
                db,
                DatabaseNamespace::new(&database.tenant, &database.project).unwrap(),
            ))
        } else {
            None
        };
        *fixture.endpoint_config.lock().unwrap() = Some(fixture.config.clone());
        let config = &fixture.config;
        build(config).await;
        retrieval::pgvector_bootstrap(config).await.unwrap();
        let original = plan(config).await;
        retrieval::publish_pgvector(config, &original)
            .await
            .unwrap();
        let create = change(inspected(config).await, PgvectorAnnOperation::Create);
        let before = fixture.calls.load(Ordering::SeqCst);
        let cli_case = !sql_mode && matches!(create.index.policy, PgvectorAnnConfig::Hnsw { .. });
        if cli_case {
            let status = cli(&fixture, "pgvector-ann-status", None::<&Value>);
            assert_eq!(
                status["inspection"]["index"]["index_name"],
                create.index.index_name
            );
            cli(&fixture, "pgvector-ann-manage", Some(&create));
            assert_eq!(
                cli(&fixture, "pgvector-ann-reconcile", Some(&create))["reconciled"],
                true
            );
        } else {
            retrieval::manage_pgvector_ann(config, &create)
                .await
                .unwrap();
        }
        assert_eq!(
            fixture.calls.load(Ordering::SeqCst),
            before,
            "DDL must never embed"
        );
        if let Some((db, namespace)) = &sql {
            let stored: Value = db
                .objects(namespace.clone())
                .load("pgvector-ann-management")
                .await
                .unwrap()
                .unwrap();
            assert_eq!(stored["completed"]["present"], true);
            assert!(
                !fixture
                    .dir
                    .path()
                    .join("retrieval/pgvector-ann-management.json")
                    .exists(),
                "SQL must not fall back to a file intent"
            );
        } else {
            assert!(fixture
                .dir
                .path()
                .join("retrieval/pgvector-ann-management.json")
                .exists());
        }
        let (app, url, server) = host(config.clone()).await;
        let response = query(&url).await;
        assert_eq!(response.status(), 200);
        assert_eq!(
            response.json::<Value>().await.unwrap()["hits"][0]["chunk"]["text"],
            "Interrupted writes require reconciliation."
        );
        let fresh = plan(config).await;
        retrieval::publish_pgvector(config, &fresh).await.unwrap();
        let before = fixture.calls.load(Ordering::SeqCst);
        assert_ne!(query(&url).await.status(), 200);
        assert_eq!(
            fixture.calls.load(Ordering::SeqCst),
            before,
            "stale generation must fail before embedding"
        );
        server.abort();
        drop(app);
        let drop = change(
            serde_json::from_value(
                retrieval::pgvector_ann_inspect(config, &create.index)
                    .await
                    .unwrap()["inspection"]
                    .clone(),
            )
            .unwrap(),
            PgvectorAnnOperation::Drop,
        );
        if cli_case {
            assert_eq!(
                cli(&fixture, "pgvector-ann-inspect", Some(&drop.index))["inspection"]["present"],
                true
            );
            cli(&fixture, "pgvector-ann-manage", Some(&drop));
        } else {
            retrieval::manage_pgvector_ann(config, &drop).await.unwrap();
        }
        assert_eq!(
            retrieval::pgvector_ann_inspect(config, &create.index)
                .await
                .unwrap()["inspection"]["present"],
            false
        );
        if let Some((db, _)) = sql {
            db.close().await;
        }
    }
}

#[tokio::test]
#[ignore = "owned loopback PostgreSQL: real CREATE/DROP commit-ack loss, exact operation inspection and no automatic DDL retry"]
async fn app_ann_lost_commit_ack_reconciles_create_and_drop_exactly() {
    wire(true, false).await;
}
#[tokio::test]
#[ignore = "owned loopback PostgreSQL: withheld CREATE commit remains pending despite current physical absence"]
async fn app_ann_precommit_disconnect_absence_never_grants_retry() {
    wire(false, false).await;
}

#[tokio::test]
#[ignore = "owned PostgreSQL: CREATE/DROP ACK loss with protected SQL intents and no filesystem fallback"]
async fn app_ann_sql_lost_commit_ack_keeps_sql_intent_and_reconciles() {
    wire(true, true).await;
}

#[tokio::test]
#[ignore = "owned PostgreSQL16+vector: full metered App 12001-chunk build/incremental reuse, ANN publication and HTTP retrieval; fixture only"]
async fn app_ann_12001_same_source_build_reuse_publish_and_http_retrieval() {
    let mut fixture = setup().await;
    fixture.config.retrieval.lexical_weight = 0.0;
    fixture.config.retrieval.require_semantic_match = true;
    let target = fixture.config.retrieval.pgvector.as_mut().unwrap();
    target.ann = Some(hnsw());
    target.max_points = 12_001;
    fixture
        .config
        .retrieval
        .embedding
        .as_mut()
        .unwrap()
        .max_total_cost_micros = 20_000;
    fixture.config.retrieval.embedding.as_mut().unwrap().model = ann_uniform_fixture::MODEL.into();
    *fixture.endpoint_config.lock().unwrap() = Some(fixture.config.clone());
    let store = FileCorpusStore::new(fixture.dir.path().join("knowledge"));
    store.remove("policy", Some(1)).await.unwrap();
    let snapshot = ingest(
        &store,
        ann_uniform_fixture::document(),
        &ann_uniform_fixture::chunker(),
        Some(2),
    )
    .await
    .unwrap();
    assert_eq!(snapshot.chunks.len(), 12_001);
    let config = &fixture.config;
    build(config).await;
    let before = fixture.calls.load(Ordering::SeqCst);
    assert_eq!(before, 376);
    let status = retrieval::index_status(config).await.unwrap();
    retrieval::update_index(
        config,
        snapshot.revision,
        status["configuration_binding"].as_str().unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(
        fixture.calls.load(Ordering::SeqCst),
        before,
        "unchanged 12001-point ANN update must reuse exact vectors"
    );
    retrieval::pgvector_bootstrap(config).await.unwrap();
    let publication = plan(config).await;
    let published = retrieval::publish_pgvector(config, &publication)
        .await
        .unwrap();
    assert_eq!(published["publication"]["active"]["points"], 12_001);
    let create = change(inspected(config).await, PgvectorAnnOperation::Create);
    retrieval::manage_pgvector_ann(config, &create)
        .await
        .unwrap();
    let (app, url, server) = host(config.clone()).await;
    let response = reqwest::Client::new()
        .post(&url)
        .bearer_auth(TOKEN)
        .json(&RetrievalQuery::new(ann_uniform_fixture::QUERY))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let result = response.json::<Value>().await.unwrap();
    assert!(!result["hits"].as_array().unwrap().is_empty());
    for hit in result["hits"].as_array().unwrap() {
        let id = hit["chunk"]["id"].as_str().unwrap();
        let original = snapshot.chunks.iter().find(|chunk| chunk.id == id).unwrap();
        assert_eq!(hit["chunk"]["text"], original.text);
    }
    assert_eq!(fixture.calls.load(Ordering::SeqCst), before + 1);
    server.abort();
    drop(app);
    let drop = change(inspected(config).await, PgvectorAnnOperation::Drop);
    retrieval::manage_pgvector_ann(config, &drop).await.unwrap();
}

async fn saved_intent(fixture: &Fixture) -> Value {
    if let Some(config) = &fixture.config.database {
        use taskloom::runtime::database::{DatabaseNamespace, DatabaseOptions, SqlDatabase};
        let db = SqlDatabase::connect(
            &std::env::var(&config.url_env).unwrap(),
            DatabaseOptions::default(),
        )
        .await
        .unwrap();
        let value = db
            .objects(DatabaseNamespace::new(&config.tenant, &config.project).unwrap())
            .load("pgvector-ann-management")
            .await
            .unwrap()
            .unwrap();
        db.close().await;
        assert!(!fixture
            .dir
            .path()
            .join("retrieval/pgvector-ann-management.json")
            .exists());
        value
    } else {
        serde_json::from_slice(
            &std::fs::read(
                fixture
                    .dir
                    .path()
                    .join("retrieval/pgvector-ann-management.json"),
            )
            .unwrap(),
        )
        .unwrap()
    }
}
async fn wire(after_commit: bool, sql_mode: bool) {
    use pg_commit_proxy::{Fault, Proxy};
    let mut fixture = setup().await;
    let mut url =
        reqwest::Url::parse(&std::env::var("TASKLOOM_TEST_PGVECTOR_URL").unwrap()).unwrap();
    let upstream = format!("{}:{}", url.host_str().unwrap(), url.port().unwrap_or(5432))
        .parse()
        .unwrap();
    let proxy = Proxy::start(upstream).await;
    url.set_host(Some("127.0.0.1")).unwrap();
    url.set_port(Some(proxy.addr.port())).unwrap();
    let pairs: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(key, _)| key != "sslmode")
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    url.query_pairs_mut()
        .clear()
        .extend_pairs(pairs)
        .append_pair("sslmode", "disable");
    let env = format!("TASKLOOM_ANN_WIRE_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&env, url.as_str());
    fixture.config.retrieval.pgvector.as_mut().unwrap().url_env = env;
    fixture.config.retrieval.pgvector.as_mut().unwrap().ann = Some(hnsw());
    if sql_mode {
        let database = AppDatabase {
            url_env: "TASKLOOM_TEST_PGVECTOR_URL".into(),
            tenant: "ann-wire".into(),
            project: uuid::Uuid::new_v4().simple().to_string(),
            max_connections: 4,
            max_record_bytes: 64 * 1024 * 1024,
            lease_ms: 10000,
        };
        database.migrate().await.unwrap();
        fixture.config.database = Some(database);
        let stores = AppStores::open(&fixture.config).await.unwrap();
        ingest(
            &stores.corpus,
            Document {
                id: "policy".into(),
                title: "Recovery policy".into(),
                source: "fixture:policy".into(),
                text: "Interrupted writes require reconciliation.".into(),
                metadata: Default::default(),
            },
            &WindowChunker::default(),
            Some(0),
        )
        .await
        .unwrap();
        stores.close().await;
    }
    *fixture.endpoint_config.lock().unwrap() = Some(fixture.config.clone());
    let config = &fixture.config;
    build(config).await;
    retrieval::pgvector_bootstrap(config).await.unwrap();
    let publication = plan(config).await;
    retrieval::publish_pgvector(config, &publication)
        .await
        .unwrap();
    let create = change(inspected(config).await, PgvectorAnnOperation::Create);
    let before = fixture.calls.load(Ordering::SeqCst);
    proxy.arm(if after_commit {
        Fault::AfterCommit
    } else {
        Fault::BeforeCommit
    });
    assert!(retrieval::manage_pgvector_ann(config, &create)
        .await
        .is_err());
    let pending = saved_intent(&fixture).await;
    assert!(pending["completed"].is_null());
    let metrics = proxy.metrics();
    assert!(retrieval::manage_pgvector_ann(config, &create)
        .await
        .is_err());
    assert_eq!(
        proxy.metrics(),
        metrics,
        "pending replay must not contact the remote ANN target"
    );
    if after_commit {
        assert_eq!(metrics.withheld_confirmations, 1);
        let recovered = retrieval::reconcile_pgvector_ann(config, &create)
            .await
            .unwrap();
        assert_eq!(recovered["intent"]["completed"]["present"], true);
        let before_reuse = proxy.metrics();
        assert_eq!(
            retrieval::manage_pgvector_ann(config, &create)
                .await
                .unwrap()["reused_confirmed_intent"],
            true
        );
        assert_eq!(
            proxy.metrics(),
            before_reuse,
            "confirmed operation reuse must not repeat remote DDL or inspection"
        );
        let drop = change(inspected(config).await, PgvectorAnnOperation::Drop);
        proxy.arm(Fault::AfterCommit);
        assert!(retrieval::manage_pgvector_ann(config, &drop).await.is_err());
        assert!(retrieval::manage_pgvector_ann(config, &drop).await.is_err());
        let observed = retrieval::pgvector_ann_inspect(config, &drop.index)
            .await
            .unwrap();
        assert_eq!(observed["inspection"]["present"], false);
        assert!(observed["inspection"]["last_operation_binding"].is_string());
        let recovered = retrieval::reconcile_pgvector_ann(config, &drop)
            .await
            .unwrap();
        assert_eq!(recovered["intent"]["completed"]["present"], false);
        assert_eq!(proxy.metrics().withheld_confirmations, 2);
    } else {
        assert_eq!(metrics.withheld_requests, 1);
        // Wait for the dropped connection to roll its transaction back; a
        // failed read is not converted into a successful reconciliation.
        let mut last = None;
        for _ in 0..30 {
            match retrieval::pgvector_ann_status(config).await {
                Ok(value) => {
                    last = Some(value);
                    break;
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
        let observed = last.expect("bounded rollback inspection");
        assert_eq!(observed["inspection"]["present"], false);
        assert!(observed["inspection"]["last_operation_binding"].is_null());
        assert!(retrieval::reconcile_pgvector_ann(config, &create)
            .await
            .is_err());
        assert!(retrieval::manage_pgvector_ann(config, &create)
            .await
            .is_err());
        let pending = saved_intent(&fixture).await;
        assert!(pending["completed"].is_null());
        assert_eq!(pending["rejected_before_commit"], false);
    }
    assert_eq!(
        fixture.calls.load(Ordering::SeqCst),
        before,
        "all DDL/inspection must use zero embedding calls"
    );
}
