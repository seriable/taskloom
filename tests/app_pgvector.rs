#![cfg(all(feature = "app", feature = "database"))]
//! Real App/filesystem/HTTP + owned PostgreSQL integration; no learned model.
use axum::{extract::State, routing::post, Json, Router};
use serde_json::{json, Value};
use sqlx::{postgres::PgPoolOptions, Row};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use taskloom::runtime::{app::*, rag::*, RuntimeError};

const TOKEN: &str = "pgvector-app-fixture-operator-token";
#[path = "support/pgvector_ann.rs"]
mod ann_tests;
#[path = "support/ann_uniform_fixture.rs"]
mod ann_uniform_fixture;
#[path = "support/pg_commit_proxy.rs"]
mod pg_commit_proxy;
#[derive(Clone)]
struct Endpoint {
    config: Arc<Mutex<Option<AppConfig>>>,
    calls: Arc<AtomicUsize>,
}
async fn embeddings(State(state): State<Endpoint>, Json(body): Json<Value>) -> Json<Value> {
    let config = state.config.lock().unwrap().clone().unwrap();
    let status = retrieval::index_status(&config).await.unwrap();
    assert!(
        status["embedding_spend"]["requests"].as_u64().unwrap()
            > state.calls.load(Ordering::SeqCst) as u64
    );
    assert!(
        status["embedding_spend"]["reserved_or_unknown_micros"]
            .as_u64()
            .unwrap()
            >= 10
    );
    state.calls.fetch_add(1, Ordering::SeqCst);
    Json(
        json!({"data":body["input"].as_array().unwrap().iter().enumerate().map(|(index,text)|json!({"index":index,"embedding":if body["model"]==ann_uniform_fixture::MODEL {ann_uniform_fixture::vector(text.as_str().unwrap())} else {vec![1.0_f32,0.5]}})).collect::<Vec<_>>(),"usage":{"prompt_tokens":3,"total_tokens":3}}),
    )
}
struct Fixture {
    dir: tempfile::TempDir,
    config: AppConfig,
    calls: Arc<AtomicUsize>,
    provider: tokio::task::JoinHandle<()>,
    endpoint_config: Arc<Mutex<Option<AppConfig>>>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.provider.abort();
    }
}
async fn setup() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let saved = Arc::new(Mutex::new(None));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let state = Endpoint {
        config: saved.clone(),
        calls: calls.clone(),
    };
    let provider = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new()
                .route("/v1/embeddings", post(embeddings))
                .with_state(state),
        )
        .await
        .unwrap()
    });
    let key_env = format!(
        "TASKLOOM_APP_PGVECTOR_KEY_{}",
        uuid::Uuid::new_v4().simple()
    );
    std::env::set_var(&key_env, "loopback-fixture-key");
    let config = AppConfig {
        state_dir: dir.path().into(),
        retrieval: AppRetrieval {
            mode: RetrievalMode::Hybrid,
            incremental_index: true,
            embedding: Some(AppEmbedding {
                provider: AppProvider::Openai {
                    base_url: endpoint,
                    key_env,
                    namespace: "pgvector-protocol-fixture".into(),
                },
                model: "fixture-embedding".into(),
                currency: "USD".into(),
                input_micros_per_million_tokens: 1_000_000,
                max_request_cost_micros: 10,
                max_total_cost_micros: 200,
                max_input_bytes: 128 * 1024,
                timeout_ms: 5000,
            }),
            pgvector: Some(PgvectorConfig {
                url_env: "TASKLOOM_TEST_PGVECTOR_URL".into(),
                namespace: format!("app-fixture-{}", uuid::Uuid::new_v4()),
                index_name: "knowledge".into(),
                timeout_ms: 10000,
                max_connections: 4,
                max_points: 10000,
                max_dimensions: 4096,
                ann: None,
            }),
            ..Default::default()
        },
        ..Default::default()
    };
    *saved.lock().unwrap() = Some(config.clone());
    ingest(
        &FileCorpusStore::new(dir.path().join("knowledge")),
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
    Fixture {
        dir,
        config,
        calls,
        provider,
        endpoint_config: saved,
    }
}
async fn build(config: &AppConfig) {
    let status = retrieval::index_status(config).await.unwrap();
    retrieval::build_index(
        config,
        status["corpus_revision"].as_u64().unwrap(),
        status["configuration_binding"].as_str().unwrap(),
    )
    .await
    .unwrap();
}
async fn plan(config: &AppConfig) -> retrieval::PgvectorPublicationPlan {
    let status = retrieval::index_status(config).await.unwrap();
    let remote = retrieval::pgvector_status(config).await.unwrap();
    retrieval::PgvectorPublicationPlan {
        expected_revision: status["corpus_revision"].as_u64().unwrap(),
        retrieval_binding: status["configuration_binding"].as_str().unwrap().into(),
        index_binding: serde_json::from_value(status["index_binding"].clone()).unwrap(),
        expected_active: serde_json::from_value(remote["active"].clone()).unwrap(),
    }
}
async fn pool() -> sqlx::PgPool {
    PgPoolOptions::new()
        .max_connections(4)
        .connect(&std::env::var("TASKLOOM_TEST_PGVECTOR_URL").expect("owned fixture URL"))
        .await
        .unwrap()
}
async fn cleanup(pool: &sqlx::PgPool, target: &str) {
    sqlx::query("DELETE FROM public.taskloom_pgvector_active WHERE target_binding=$1")
        .bind(target)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM public.taskloom_pgvector_generations WHERE target_binding=$1")
        .bind(target)
        .execute(pool)
        .await
        .unwrap();
}
async fn host(config: AppConfig) -> (Arc<Application>, String, tokio::task::JoinHandle<()>) {
    let app = Application::open(config).await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "http://{}/api/knowledge/search",
        listener.local_addr().unwrap()
    );
    let copy = app.clone();
    let task = tokio::spawn(async move { serve(listener, copy, TOKEN.into()).await.unwrap() });
    (app, url, task)
}
async fn query(url: &str) -> reqwest::Response {
    reqwest::Client::new()
        .post(url)
        .bearer_auth(TOKEN)
        .json(&RetrievalQuery::new("unrelated terms"))
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn pgvector_configuration_preview_is_cold_and_rejects_unsupported_combinations() {
    let fixture = setup().await;
    let mut cold = fixture.config.clone();
    cold.retrieval.pgvector.as_mut().unwrap().url_env = format!(
        "TASKLOOM_MISSING_PGVECTOR_{}",
        uuid::Uuid::new_v4().simple()
    );
    if let AppProvider::Openai { key_env, .. } =
        &mut cold.retrieval.embedding.as_mut().unwrap().provider
    {
        *key_env = format!(
            "TASKLOOM_MISSING_EMBEDDING_{}",
            uuid::Uuid::new_v4().simple()
        );
    }
    cold.validate().unwrap();
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 0);
    for setting in 0..3 {
        let mut config = fixture.config.clone();
        match setting {
            0 => config.retrieval.live_index = true,
            1 => config.retrieval.query_prefix = "unapproved prefix".into(),
            _ => config.retrieval.semantic_min_lexical_terms = 1,
        };
        assert!(config.validate().is_err());
    }
    assert!(!fixture
        .dir
        .path()
        .join("retrieval/pgvector-publication.json")
        .exists());
}

#[tokio::test]
#[ignore = "requires owned PostgreSQL16+pgvector TASKLOOM_TEST_PGVECTOR_URL; actual App/HTTP publication and empty-generation controls"]
async fn app_publication_http_local_truth_known_cas_refusal_and_empty_clear() {
    let fixture = setup().await;
    let config = &fixture.config;
    build(config).await;
    retrieval::pgvector_bootstrap(config).await.unwrap();
    let original = plan(config).await;
    let published = retrieval::publish_pgvector(config, &original)
        .await
        .unwrap();
    assert_eq!(published["publication"]["active"]["revision"], 1);
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 1);
    let (app, url, server) = host(config.clone()).await;
    let response = query(&url).await;
    assert_eq!(response.status(), 200);
    let result: Value = response.json().await.unwrap();
    assert_eq!(
        result["hits"][0]["chunk"]["text"],
        "Interrupted writes require reconciliation."
    );
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 2);
    // An explicit stale CAS must be recorded as known refusal, not unknown.
    assert!(matches!(
        retrieval::publish_pgvector(config, &original).await,
        Err(RuntimeError::Conflict(_))
    ));
    let state = retrieval::pgvector_status(config).await.unwrap();
    assert_eq!(state["local_publication"]["rejected_before_commit"], true);
    assert_eq!(
        state["local_publication"]["rejected_plans"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let fresh = plan(config).await;
    let published = retrieval::publish_pgvector(config, &fresh).await.unwrap();
    assert_eq!(published["publication"]["active"]["revision"], 2);
    assert_eq!(
        published["publication"]["rejected_plans"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let before = fixture.calls.load(Ordering::SeqCst);
    assert_ne!(query(&url).await.status(), 200);
    assert_eq!(
        fixture.calls.load(Ordering::SeqCst),
        before,
        "old reader revision fails before paid embedding"
    );
    server.abort();
    drop(app);
    let store = FileCorpusStore::new(fixture.dir.path().join("knowledge"));
    store.remove("policy", Some(1)).await.unwrap();
    let status = retrieval::index_status(config).await.unwrap();
    retrieval::update_index(config, 2, status["configuration_binding"].as_str().unwrap())
        .await
        .unwrap();
    let clear = plan(config).await;
    let cleared = retrieval::publish_pgvector(config, &clear).await.unwrap();
    assert_eq!(cleared["publication"]["active"]["points"], 0);
    let (app, url, server) = host(config.clone()).await;
    let response = query(&url).await;
    assert_eq!(response.status(), 200);
    assert!(response.json::<Value>().await.unwrap()["hits"]
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(fixture.calls.load(Ordering::SeqCst), before);
    server.abort();
    drop(app);
    let pool = pool().await;
    cleanup(
        &pool,
        cleared["publication"]["target_binding"].as_str().unwrap(),
    )
    .await;
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires owned PostgreSQL+pgvector; injects a local final-checkpoint failure after actual remote commit"]
async fn app_durable_intent_unknown_commit_exact_reconcile_scope_and_aba() {
    let fixture = setup().await;
    let config = &fixture.config;
    build(config).await;
    retrieval::pgvector_bootstrap(config).await.unwrap();
    let original = plan(config).await;
    let pool = pool().await;
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE public.taskloom_pgvector_points IN SHARE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let copy = config.clone();
    let copied_plan = original.clone();
    let publishing =
        tokio::spawn(async move { retrieval::publish_pgvector(&copy, &copied_plan).await });
    let path = fixture
        .dir
        .path()
        .join("retrieval/pgvector-publication.json");
    let pending = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(bytes) = std::fs::read(&path) {
                if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
                    if value["active"].is_null() {
                        break value;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert!(pending["generation_binding"]
        .as_str()
        .is_some_and(|v| v.len() == 64));
    assert_eq!(pending["expected_revision"], 1);
    let target = pending["target_binding"].as_str().unwrap();
    let active: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM public.taskloom_pgvector_active WHERE target_binding=$1",
    )
    .bind(target)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(active, 0, "durable local intent must precede remote commit");
    // Keep the exact original intent, but make only the final checkpoint fail.
    // This is an actual fs publication failure after SQL commit, not a claim
    // that a fixture can reproduce an arbitrary TCP COMMIT acknowledgement.
    let saved = path.with_extension("saved-intent");
    std::fs::rename(&path, &saved).unwrap();
    std::fs::create_dir(&path).unwrap();
    lock.rollback().await.unwrap();
    let result = publishing.await.unwrap();
    std::fs::remove_dir(&path).unwrap();
    std::fs::rename(saved, &path).unwrap();
    assert!(result.is_err());
    let state = retrieval::pgvector_status(config).await.unwrap();
    assert_eq!(state["active"]["revision"], 1);
    assert!(state["local_publication"]["active"].is_null());
    assert!(retrieval::publish_pgvector(config, &original)
        .await
        .unwrap_err()
        .to_string()
        .contains("pending/unknown"));
    let altered = plan(config).await;
    assert!(retrieval::reconcile_pgvector(config, &altered)
        .await
        .is_err());
    let recovered = retrieval::reconcile_pgvector(config, &original)
        .await
        .unwrap();
    assert_eq!(recovered["network_writes"], false);
    assert_eq!(recovered["publication"]["active"]["revision"], 1);
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 1);
    // Same local files in another source root cannot inherit publication scope.
    let other = tempfile::tempdir().unwrap();
    for dir in ["knowledge", "retrieval"] {
        std::fs::create_dir(other.path().join(dir)).unwrap();
        for entry in std::fs::read_dir(fixture.dir.path().join(dir)).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_file() {
                std::fs::copy(entry.path(), other.path().join(dir).join(entry.file_name()))
                    .unwrap();
            }
        }
    }
    let mut foreign = config.clone();
    foreign.state_dir = other.path().into();
    assert!(Application::open(foreign).await.is_err());
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 1);
    let row = sqlx::query(
        "SELECT namespace FROM public.taskloom_pgvector_active WHERE target_binding=$1",
    )
    .bind(target)
    .fetch_one(&pool)
    .await
    .unwrap();
    let mut remote_config = config.retrieval.pgvector.clone().unwrap();
    remote_config.namespace = row.get("namespace");
    let remote = PgvectorClient::with_pool(remote_config, pool.clone()).unwrap();
    let generation: Value = serde_json::from_slice(
        &std::fs::read(fixture.dir.path().join("retrieval/index.json")).unwrap(),
    )
    .unwrap();
    let snapshot: CorpusSnapshot = serde_json::from_value(generation["snapshot"].clone()).unwrap();
    let index: EmbeddingIndex = serde_json::from_value(generation["index"].clone()).unwrap();
    let active: PgvectorActive = serde_json::from_value(state["active"].clone()).unwrap();
    remote
        .publish(
            &snapshot,
            Some(&index),
            &index.model_identity,
            Some(&active),
        )
        .await
        .unwrap();
    assert!(retrieval::reconcile_pgvector(config, &original)
        .await
        .unwrap_err()
        .to_string()
        .contains("revision differs"));
    assert!(Application::open(config.clone()).await.is_err());
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 1);
    let next = plan(config).await;
    let final_state = retrieval::publish_pgvector(config, &next).await.unwrap();
    assert_eq!(final_state["publication"]["active"]["revision"], 3);
    cleanup(&pool, target).await;
    pool.close().await;
}

// Unlike the filesystem checkpoint test above, this relay observes PostgreSQL's
// actual COMMIT command completion and withholds its entire frame from SQLx.
#[tokio::test]
#[ignore = "requires owned loopback PostgreSQL+pgvector; retains database and filesystem evidence"]
async fn app_pgvector_tcp_commit_ack_loss_keeps_pending_and_exact_reconcile() {
    wire_commit_case(true).await;
}

#[tokio::test]
#[ignore = "requires owned loopback PostgreSQL+pgvector; retains database and filesystem evidence"]
async fn app_pgvector_tcp_precommit_disconnect_keeps_pending_without_publication() {
    wire_commit_case(false).await;
}

async fn wire_commit_case(after_commit: bool) {
    use pg_commit_proxy::{Fault, Proxy};
    let mut fixture = setup().await;
    fixture.dir.disable_cleanup(true);
    let mut url =
        reqwest::Url::parse(&std::env::var("TASKLOOM_TEST_PGVECTOR_URL").unwrap()).unwrap();
    let upstream: std::net::SocketAddr =
        format!("{}:{}", url.host_str().unwrap(), url.port().unwrap_or(5432))
            .parse()
            .expect("numeric owned loopback fixture address");
    let proxy = Proxy::start(upstream).await;
    url.set_host(Some("127.0.0.1")).unwrap();
    url.set_port(Some(proxy.addr.port())).unwrap();
    let pairs: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(key, _)| key != "sslmode")
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    url.query_pairs_mut()
        .clear()
        .extend_pairs(pairs)
        .append_pair("sslmode", "disable");
    let env = format!("TASKLOOM_PGVECTOR_WIRE_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&env, url.as_str());
    fixture.config.retrieval.pgvector.as_mut().unwrap().url_env = env.clone();
    let config = &fixture.config;
    build(config).await;
    retrieval::pgvector_bootstrap(config).await.unwrap();
    let original = plan(config).await;
    let spend = retrieval::index_status(config).await.unwrap()["embedding_spend"].clone();
    let baseline = proxy.metrics();
    proxy.arm(if after_commit {
        Fault::AfterCommit
    } else {
        Fault::BeforeCommit
    });
    let error = retrieval::publish_pgvector(config, &original)
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("commit"),
        "expected uncertain commit error"
    );
    let fault = proxy.metrics();
    assert_eq!(fault.commit_requests - baseline.commit_requests, 1);
    assert_eq!(fault.generation_inserts - baseline.generation_inserts, 1);
    assert_eq!(fault.point_inserts - baseline.point_inserts, 1);
    assert_eq!(fault.active_updates - baseline.active_updates, 1);
    assert_eq!(fault.active_inserts - baseline.active_inserts, 1);
    assert_eq!(fault.generation_deletes - baseline.generation_deletes, 1);
    assert_eq!(
        fault.forwarded_confirmations,
        baseline.forwarded_confirmations
    );
    assert_eq!(fault.withheld_confirmations, usize::from(after_commit));
    assert_eq!(fault.withheld_requests, usize::from(!after_commit));
    assert_eq!(
        fault.commit_confirmations - baseline.commit_confirmations,
        usize::from(after_commit)
    );
    let path = fixture
        .dir
        .path()
        .join("retrieval/pgvector-publication.json");
    let pending: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert!(pending["active"].is_null());
    assert_eq!(pending["expected_revision"], 1);
    assert_ne!(pending["rejected_before_commit"], true);
    let target = pending["target_binding"].as_str().unwrap();
    // Independent direct connection bypasses the fault relay entirely.
    let witness = pool().await;
    let pid = fault
        .fault_backend_pid
        .expect("backend PID observed without cancel secret");
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let alive: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE pid=$1)")
                    .bind(pid)
                    .fetch_one(&witness)
                    .await
                    .unwrap();
            if !alive {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    async fn witness_state(pool: &sqlx::PgPool, target: &str) -> Value {
        let row = sqlx::query("SELECT (SELECT count(*) FROM public.taskloom_pgvector_active WHERE target_binding=$1) AS active_rows,(SELECT coalesce(max(revision),0) FROM public.taskloom_pgvector_active WHERE target_binding=$1) AS revision,(SELECT count(*) FROM public.taskloom_pgvector_generations WHERE target_binding=$1) AS generations,(SELECT count(*) FROM public.taskloom_pgvector_points p JOIN public.taskloom_pgvector_generations g ON p.namespace=g.namespace AND p.index_name=g.index_name AND p.generation_binding=g.binding WHERE g.target_binding=$1) AS points")
            .bind(target).fetch_one(pool).await.unwrap();
        let vectors: i64 = sqlx::query_scalar("SELECT count(*) FROM public.taskloom_pgvector_points p JOIN public.taskloom_pgvector_generations g ON p.namespace=g.namespace AND p.index_name=g.index_name AND p.generation_binding=g.binding JOIN public.taskloom_pgvector_active a ON a.namespace=g.namespace AND a.index_name=g.index_name AND a.generation_binding=g.binding WHERE g.target_binding=$1 AND g.dimensions=2 AND g.points=1 AND public.vector_dims(p.embedding)=2 AND p.embedding OPERATOR(public.=) '[1,0.5]'::public.vector")
            .bind(target).fetch_one(pool).await.unwrap();
        let generation: Option<String> = sqlx::query_scalar("SELECT generation_binding FROM public.taskloom_pgvector_active WHERE target_binding=$1")
            .bind(target).fetch_optional(pool).await.unwrap().flatten();
        json!({"active_rows":row.get::<i64,_>("active_rows"),"revision":row.get::<i64,_>("revision"),"generations":row.get::<i64,_>("generations"),"points":row.get::<i64,_>("points"),"complete_active_vectors":vectors,"generation_binding":generation})
    }
    let observed = witness_state(&witness, target).await;
    let expected = i64::from(after_commit);
    assert_eq!(
        observed,
        json!({"active_rows":expected,"revision":expected,"generations":expected,"points":expected,"complete_active_vectors":expected,"generation_binding":if after_commit {pending["generation_binding"].clone()} else {Value::Null}})
    );
    assert!(retrieval::publish_pgvector(config, &original)
        .await
        .unwrap_err()
        .to_string()
        .contains("pending/unknown"));
    let mut changed = if after_commit {
        // A fresh otherwise valid plan now sees the committed remote revision;
        // it must still not replace the persisted original unknown attempt.
        plan(config).await
    } else {
        original.clone()
    };
    if !after_commit {
        changed.expected_revision += 1;
    }
    let changed_error = retrieval::publish_pgvector(config, &changed)
        .await
        .unwrap_err();
    if after_commit {
        assert!(changed_error.to_string().contains("pending/unknown"));
    }
    assert!(retrieval::reconcile_pgvector(config, &changed)
        .await
        .is_err());
    assert!(Application::open(config.clone()).await.is_err());
    let recovery = retrieval::reconcile_pgvector(config, &original).await;
    if after_commit {
        let receipt = recovery.unwrap();
        assert_eq!(receipt["network_writes"], false);
        assert_eq!(receipt["publication"]["active"]["revision"], 1);
        assert_eq!(
            receipt["publication"]["active"]["generation_binding"],
            pending["generation_binding"]
        );
        // Opening the App again validates the adopted generation over a fresh connection.
        drop(Application::open(config.clone()).await.unwrap());
    } else {
        assert!(recovery.is_err(), "uncommitted data must never be adopted");
        let still_pending: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(still_pending, pending);
    }
    assert_eq!(witness_state(&witness, target).await, observed);
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        retrieval::index_status(config).await.unwrap()["embedding_spend"],
        spend
    );
    let final_metrics = proxy.metrics();
    assert_eq!(final_metrics.generation_inserts, fault.generation_inserts);
    assert_eq!(final_metrics.point_inserts, fault.point_inserts);
    assert_eq!(final_metrics.active_updates, fault.active_updates);
    assert_eq!(final_metrics.active_inserts, fault.active_inserts);
    assert_eq!(final_metrics.generation_deletes, fault.generation_deletes);
    let evidence = json!({"scenario":if after_commit {"backend_commit_completion_withheld"} else {"frontend_commit_request_withheld"},"fixture_root":fixture.dir.path(),"target_binding":target,"generation_binding":pending["generation_binding"],"baseline":baseline,"fault":fault,"final_metrics":final_metrics,"direct_witness":observed,"embedding_calls":fixture.calls.load(Ordering::SeqCst),"spend_unchanged":true,"database_retained":true,"exact_original_reconcile_succeeded":after_commit});
    let output = std::path::PathBuf::from(
        std::env::var("TASKLOOM_TEST_PGVECTOR_WIRE_RECEIPTS").expect("retained evidence directory"),
    );
    assert!(output.is_absolute());
    std::fs::create_dir_all(&output).unwrap();
    let name = if after_commit {
        "after-commit.json"
    } else {
        "before-commit.json"
    };
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output.join(name))
        .and_then(|file| {
            serde_json::to_writer_pretty(file, &evidence).map_err(std::io::Error::other)
        })
        .unwrap();
    witness.close().await;
    std::env::remove_var(env);
}

#[cfg(feature = "native-credentials")]
#[tokio::test]
#[ignore = "requires owned PostgreSQL TASKLOOM_TEST_PGVECTOR_URL; fences only its unique build lease during a paused ADC refresh"]
async fn native_embedding_auth_refresh_rechecks_sql_owner_before_model_send() {
    use taskloom::native_providers::{auth::NativeAuthConfig, NativeProtocol};
    #[derive(Clone)]
    struct Refresh {
        entered: Arc<tokio::sync::Notify>,
        release: Arc<tokio::sync::Notify>,
    }
    async fn token(State(state): State<Refresh>) -> Json<Value> {
        state.entered.notify_one();
        state.release.notified().await;
        Json(
            json!({"access_token":"fixture-refreshed-access","token_type":"Bearer","expires_in":3600}),
        )
    }
    async fn predict(State(calls): State<Arc<AtomicUsize>>) -> Json<Value> {
        calls.fetch_add(1, Ordering::SeqCst);
        Json(
            json!({"predictions":[{"embeddings":{"values":[1.0,0.5],"statistics":{"token_count":3}}}]}),
        )
    }
    let dir = tempfile::tempdir().unwrap();
    let refresh = Refresh {
        entered: Arc::new(tokio::sync::Notify::new()),
        release: Arc::new(tokio::sync::Notify::new()),
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let token_uri = format!("http://{}/token", listener.local_addr().unwrap());
    let state = refresh.clone();
    let oauth = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new().route("/token", post(token)).with_state(state),
        )
        .await
        .unwrap()
    });
    let model_calls = Arc::new(AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!(
        "http://{}/v1/projects/p/locations/local/publishers/google",
        listener.local_addr().unwrap()
    );
    let calls = model_calls.clone();
    let provider = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new().fallback(post(predict)).with_state(calls),
        )
        .await
        .unwrap()
    });
    let path = dir.path().join("adc.json");
    std::fs::write(&path,json!({"type":"authorized_user","client_id":"fixture","client_secret":"fixture-secret","refresh_token":"fixture-refresh","token_uri":token_uri}).to_string()).unwrap();
    let project = format!("fence-{}", uuid::Uuid::new_v4().simple());
    let tenant = "cloudguard";
    let config = AppConfig {
        state_dir: dir.path().into(),
        database: Some(AppDatabase {
            url_env: "TASKLOOM_TEST_PGVECTOR_URL".into(),
            tenant: tenant.into(),
            project: project.clone(),
            max_connections: 4,
            max_record_bytes: 64 * 1024 * 1024,
            lease_ms: 10000,
        }),
        retrieval: AppRetrieval {
            incremental_index: true,
            embedding: Some(AppEmbedding {
                provider: AppProvider::Native {
                    protocol: NativeProtocol::Vertex,
                    base_url: endpoint,
                    key_env: String::new(),
                    namespace: "reviewed-fenced-fixture".into(),
                    options: NativeOptions {
                        credentials: Some(NativeAuthConfig::VertexAdc { path }),
                        ..Default::default()
                    },
                },
                model: "fixture-embedding".into(),
                currency: "USD".into(),
                input_micros_per_million_tokens: 1_000_000,
                max_request_cost_micros: 10,
                max_total_cost_micros: 50,
                max_input_bytes: 128 * 1024,
                timeout_ms: 10000,
            }),
            ..Default::default()
        },
        ..Default::default()
    };
    config.database.as_ref().unwrap().migrate().await.unwrap();
    let stores = AppStores::open(&config).await.unwrap();
    ingest(
        &stores.corpus,
        Document {
            id: "policy".into(),
            title: "Policy".into(),
            source: "fixture:policy".into(),
            text: "A fenced embedding must not dispatch.".into(),
            metadata: Default::default(),
        },
        &WindowChunker::default(),
        Some(0),
    )
    .await
    .unwrap();
    stores.close().await;
    let status = retrieval::index_status(&config).await.unwrap();
    let copy = config.clone();
    let binding = status["configuration_binding"].as_str().unwrap().to_owned();
    let building = tokio::spawn(async move { retrieval::build_index(&copy, 1, &binding).await });
    tokio::time::timeout(Duration::from_secs(5), refresh.entered.notified())
        .await
        .unwrap();
    let pending = retrieval::index_status(&config).await.unwrap();
    assert_eq!(pending["embedding_spend"]["requests"], 1);
    assert_eq!(pending["embedding_spend"]["reserved_or_unknown_micros"], 10);
    let pool = pool().await;
    let namespace = serde_json::to_string(&(tenant, &project)).unwrap();
    let fenced=sqlx::query("UPDATE public.taskloom_leases SET epoch=epoch+1,expires_ms=0 WHERE namespace=$1 AND family='app_object' AND object_id='embedding-index'").bind(&namespace).execute(&pool).await.unwrap();
    assert_eq!(fenced.rows_affected(), 1);
    refresh.release.notify_one();
    let error = building.await.unwrap().unwrap_err();
    assert!(
        error
            .to_string()
            .contains("ownership lost after authentication"),
        "{error}"
    );
    assert_eq!(model_calls.load(Ordering::SeqCst), 0);
    let final_status = retrieval::index_status(&config).await.unwrap();
    assert_eq!(
        final_status["embedding_spend"]["reserved_or_unknown_micros"],
        10
    );
    assert_eq!(final_status["index_present"], false);
    for table in ["taskloom_records", "taskloom_leases"] {
        assert!(matches!(table, "taskloom_records" | "taskloom_leases"));
        sqlx::query(&format!("DELETE FROM public.{table} WHERE namespace=$1"))
            .bind(&namespace)
            .execute(&pool)
            .await
            .unwrap();
    }
    pool.close().await;
    oauth.abort();
    provider.abort();
}
