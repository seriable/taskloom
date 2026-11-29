#![cfg(feature = "app")]
//! Real HTTP and filesystem integration using a protocol fixture, NOT a
//! learned embedding model or retrieval-quality benchmark.
use axum::{extract::State, routing::post, Json, Router};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use taskloom::runtime::{app::*, rag::*, *};

const TOKEN: &str = "retrieval-test-operator-token";

#[test]
fn semantic_lexical_admission_is_explicit_bounded_and_identity_bound() {
    let legacy = AppRetrieval::default();
    let serialized = serde_json::to_value(&legacy).unwrap();
    assert!(serialized.get("semantic_min_lexical_terms").is_none());
    let mut configured = legacy.clone();
    configured.semantic_min_lexical_terms = 2;
    configured.validate().unwrap();
    assert_ne!(serde_json::to_value(&configured).unwrap(), serialized);
    configured.semantic_min_lexical_terms = 257;
    assert!(configured.validate().is_err());
}
#[derive(Clone)]
struct Endpoint {
    root: std::path::PathBuf,
    calls: Arc<AtomicUsize>,
    usage: Option<u64>,
    delay: bool,
    delay_after_first: bool,
    dimensions: usize,
}
async fn embeddings(State(state): State<Endpoint>, Json(body): Json<Value>) -> Json<Value> {
    // A request must never reach the provider ahead of its durable reserve.
    let ledger: Value =
        serde_json::from_slice(&std::fs::read(state.root.join("retrieval/spend.json")).unwrap())
            .unwrap();
    assert!(ledger["requests"].as_u64().unwrap() > state.calls.load(Ordering::SeqCst) as u64);
    assert!(ledger["reserved_or_unknown_micros"].as_u64().unwrap() >= 10);
    state.calls.fetch_add(1, Ordering::SeqCst);
    if state.delay || state.delay_after_first && state.calls.load(Ordering::SeqCst) > 1 {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    assert_eq!(body["model"], "fixture-embedding");
    let vectors = body["input"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(i, _)| {
            let mut vector = vec![0.0; state.dimensions];
            vector[0] = 1.0;
            if state.dimensions > 1 {
                vector[1] = 0.5;
            }
            json!({"index":i,"embedding":vector})
        })
        .collect::<Vec<_>>();
    let mut response = json!({"data":vectors});
    if let Some(n) = state.usage {
        response["usage"] = json!({"prompt_tokens":n,"total_tokens":n});
    }
    Json(response)
}
type Setup = (
    tempfile::TempDir,
    AppConfig,
    Arc<AtomicUsize>,
    tokio::task::JoinHandle<()>,
);
async fn setup(usage: Option<u64>, delay: bool) -> Setup {
    setup_fail_after_first(usage, delay, false).await
}
async fn setup_fail_after_first(usage: Option<u64>, delay: bool, delay_after_first: bool) -> Setup {
    setup_with_dimensions(usage, delay, delay_after_first, 2).await
}
async fn setup_with_dimensions(
    usage: Option<u64>,
    delay: bool,
    delay_after_first: bool,
    dimensions: usize,
) -> Setup {
    assert!((1..=4096).contains(&dimensions));
    let dir = tempfile::tempdir().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let state = Endpoint {
        root: dir.path().into(),
        calls: calls.clone(),
        usage,
        delay,
        delay_after_first,
        dimensions,
    };
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new()
                .route("/v1/embeddings", post(embeddings))
                .with_state(state),
        )
        .await
        .unwrap()
    });
    // Dummy credential for this loopback fixture, never an external credential.
    let key_env = format!(
        "TASKLOOM_TEST_EMBED_{}",
        dir.path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
    );
    std::env::set_var(&key_env, "loopback-fixture-key");
    let config = AppConfig {
        state_dir: dir.path().into(),
        retrieval: AppRetrieval {
            embedding: Some(AppEmbedding {
                provider: AppProvider::Openai {
                    base_url,
                    key_env,
                    namespace: "protocol-fixture".into(),
                },
                model: "fixture-embedding".into(),
                currency: "USD".into(),
                input_micros_per_million_tokens: 1_000_000,
                max_request_cost_micros: 10,
                max_total_cost_micros: 30,
                max_input_bytes: 128 * 1024,
                timeout_ms: if delay || delay_after_first {
                    100
                } else {
                    5000
                },
            }),
            ..Default::default()
        },
        ..Default::default()
    };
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
    (dir, config, calls, server)
}

#[tokio::test]
async fn cleared_known_4096_dimension_restore_rejects_1000_chunks_before_credentials_or_payment() {
    let (dir, mut cfg, calls, provider) = setup_with_dimensions(Some(3), false, false, 4096).await;
    cfg.retrieval.incremental_index = true;
    build(&cfg).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let binding = retrieval::index_status(&cfg).await.unwrap()["configuration_binding"]
        .as_str()
        .unwrap()
        .to_owned();
    let store = FileCorpusStore::new(dir.path().join("knowledge"));
    store.remove("policy", Some(1)).await.unwrap();
    retrieval::update_index(&cfg, 2, &binding).await.unwrap();
    let document = Document {
        id: "restored".into(),
        title: "Restored".into(),
        source: "fixture:restored".into(),
        text: "x".repeat(1000),
        metadata: Default::default(),
    };
    let chunks = (0..1000)
        .map(|offset| Chunk::from_range(&document, offset, offset + 1).unwrap())
        .collect::<Vec<_>>();
    store.replace(document, chunks, Some(2)).await.unwrap();
    if let AppProvider::Openai { key_env, .. } = &cfg.retrieval.embedding.as_ref().unwrap().provider
    {
        std::env::remove_var(key_env);
    }
    let error = retrieval::update_index(&cfg, 3, &binding)
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("known vector-space limits"),
        "{error}"
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "known impossible shape must not issue even the first paid batch"
    );
    let status = retrieval::index_status(&cfg).await.unwrap();
    assert_eq!(status["embedding_spend"]["requests"], 1);
    assert!(
        status["pending_update"].is_null(),
        "preflight rejection is before a paid intent"
    );
    provider.abort();
}
async fn build(config: &AppConfig) -> Result<Value, RuntimeError> {
    let status = retrieval::index_status(config).await?;
    retrieval::build_index(
        config,
        status["corpus_revision"].as_u64().unwrap(),
        status["configuration_binding"].as_str().unwrap(),
    )
    .await
}

#[tokio::test]
async fn atomic_incremental_generation_reuses_exact_chunks_and_clears_deleted_vectors() {
    let (dir, mut cfg, calls, provider) = setup(Some(3), false).await;
    cfg.retrieval.incremental_index = true;
    build(&cfg).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let store = FileCorpusStore::new(dir.path().join("knowledge"));
    ingest(
        &store,
        Document {
            id: "new".into(),
            title: "New policy".into(),
            source: "fixture:new".into(),
            text: "A separate immutable source remains.".into(),
            metadata: Default::default(),
        },
        &WindowChunker::default(),
        Some(1),
    )
    .await
    .unwrap();
    let binding = retrieval::index_status(&cfg).await.unwrap()["configuration_binding"]
        .as_str()
        .unwrap()
        .to_owned();
    let update = retrieval::update_index(&cfg, 2, &binding).await.unwrap();
    assert_eq!(update["receipt"]["reused"], 1);
    assert_eq!(update["receipt"]["embedded"], 1);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let noop = retrieval::update_index(&cfg, 2, &binding).await.unwrap();
    assert_eq!(noop["receipt"]["embedded"], 0);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    store.remove("policy", Some(2)).await.unwrap();
    let removed = retrieval::update_index(&cfg, 3, &binding).await.unwrap();
    assert_eq!(removed["receipt"]["reused"], 1);
    assert_eq!(removed["receipt"]["removed"], 1);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    store.remove("new", Some(3)).await.unwrap();
    let cleared = retrieval::update_index(&cfg, 4, &binding).await.unwrap();
    assert_eq!(cleared["receipt"]["index_absent"], true);
    let saved: Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("retrieval/index.json")).unwrap())
            .unwrap();
    assert!(saved["index"].is_null());
    assert!(saved["snapshot"]["chunks"].as_array().unwrap().is_empty());
    assert_eq!(
        retrieval::index_status(&cfg).await.unwrap()["index_present"],
        false
    );
    assert!(retrieval::update_index(&cfg, 3, &binding).await.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    provider.abort();
}

#[tokio::test]
async fn incremental_legacy_without_snapshot_refuses_before_embedding_dispatch() {
    let (dir, mut cfg, calls, provider) = setup(Some(3), false).await;
    cfg.retrieval.incremental_index = true;
    build(&cfg).await.unwrap();
    let path = dir.path().join("retrieval/index.json");
    let generation: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_vec(&generation["index"]).unwrap()).unwrap();
    let status = retrieval::index_status(&cfg).await.unwrap();
    assert_eq!(status["index_valid"], true);
    assert!(
        retrieval::update_index(&cfg, 1, status["configuration_binding"].as_str().unwrap())
            .await
            .unwrap_err()
            .to_string()
            .contains("legacy index")
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    provider.abort();
}

#[tokio::test]
async fn interrupted_incremental_update_blocks_automatic_repayment_and_abandonment_does_not_refund()
{
    let (dir, mut cfg, calls, provider) = setup_fail_after_first(Some(3), false, true).await;
    cfg.retrieval.incremental_index = true;
    build(&cfg).await.unwrap();
    let store = FileCorpusStore::new(dir.path().join("knowledge"));
    ingest(
        &store,
        Document {
            id: "new".into(),
            title: "New".into(),
            source: "fixture:new".into(),
            text: "A changed source.".into(),
            metadata: Default::default(),
        },
        &WindowChunker::default(),
        Some(1),
    )
    .await
    .unwrap();
    let status = retrieval::index_status(&cfg).await.unwrap();
    let binding = status["configuration_binding"].as_str().unwrap();
    assert!(retrieval::update_index(&cfg, 2, binding).await.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let unknown = retrieval::index_status(&cfg).await.unwrap();
    assert_eq!(unknown["embedding_spend"]["reserved_or_unknown_micros"], 10);
    assert!(retrieval::update_index(&cfg, 2, binding)
        .await
        .unwrap_err()
        .to_string()
        .contains("pending/unknown"));
    assert!(build(&cfg).await.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let intent = unknown["pending_update_binding"].as_str().unwrap();
    assert!(
        retrieval::abandon_update(&cfg, 2, "wrong", "verified disposition")
            .await
            .is_err()
    );
    retrieval::abandon_update(&cfg, 2, intent, "discard result; unknown cost retained")
        .await
        .unwrap();
    let after = retrieval::index_status(&cfg).await.unwrap();
    assert!(after["pending_update"].is_null());
    assert_eq!(after["embedding_spend"], unknown["embedding_spend"]);
    let saved: Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("retrieval/index.json")).unwrap())
            .unwrap();
    assert_eq!(saved["abandoned"].as_array().unwrap().len(), 1);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    provider.abort();
}

#[tokio::test]
async fn native_embedding_index_reserves_before_dispatch_and_retains_unknown_usage() {
    use taskloom::native_providers::NativeProtocol;
    for protocol in [NativeProtocol::Gemini, NativeProtocol::Vertex] {
        let (_dir, mut cfg, old_calls, old_server) = setup(None, false).await;
        old_server.abort();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let state_root = cfg.state_dir.clone();
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = calls.clone();
        let server = tokio::spawn(async move {
            let endpoint = move |Json(body): Json<Value>| {
                let root = state_root.clone();
                let observed = observed.clone();
                async move {
                    let ledger: Value = serde_json::from_slice(
                        &std::fs::read(root.join("retrieval/spend.json")).unwrap(),
                    )
                    .unwrap();
                    assert_eq!(ledger["requests"], 1);
                    assert_eq!(ledger["reserved_or_unknown_micros"], 10);
                    observed.fetch_add(1, Ordering::SeqCst);
                    if protocol == NativeProtocol::Gemini {
                        assert_eq!(body["requests"][0]["model"], "models/fixture-embedding");
                        // Gemini may return no usage. The durable ceiling stays held.
                        Json(json!({"embeddings":[{"values":[1.0,0.5]}]}))
                    } else {
                        assert_eq!(body["parameters"]["autoTruncate"], false);
                        Json(
                            json!({"predictions":[{"embeddings":{"values":[1.0,0.5],"statistics":{"token_count":3,"truncated":false}}}]}),
                        )
                    }
                }
            };
            let action = if protocol == NativeProtocol::Gemini {
                "batchEmbedContents"
            } else {
                "predict"
            };
            axum::serve(
                listener,
                Router::new().route(
                    &format!("/v1/models/fixture-embedding:{action}"),
                    post(endpoint),
                ),
            )
            .await
            .unwrap();
        });
        let embedding = cfg.retrieval.embedding.as_mut().unwrap();
        let AppProvider::Openai {
            key_env, namespace, ..
        } = embedding.provider.clone()
        else {
            unreachable!()
        };
        embedding.provider = AppProvider::Native {
            options: Default::default(),
            protocol,
            base_url,
            key_env: key_env.clone(),
            namespace,
        };
        cfg.retrieval.validate().unwrap();
        let before = retrieval::index_status(&cfg).await.unwrap();
        assert_eq!(before["embedding_spend"]["requests"], 0);
        build(&cfg).await.unwrap();
        std::env::remove_var(&key_env);
        let status = retrieval::index_status(&cfg).await.unwrap();
        assert_eq!(status["index_valid"], true);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(old_calls.load(Ordering::SeqCst), 0);
        let expected = if protocol == NativeProtocol::Gemini {
            (0, 10)
        } else {
            (3, 0)
        };
        assert_eq!(status["embedding_spend"]["settled_micros"], expected.0);
        assert_eq!(
            status["embedding_spend"]["reserved_or_unknown_micros"],
            expected.1
        );
        server.abort();
    }
}
async fn host(config: AppConfig) -> (Arc<Application>, String, tokio::task::JoinHandle<()>) {
    let app = Application::open(config).await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/api", listener.local_addr().unwrap());
    let cloned = app.clone();
    let server = tokio::spawn(async move { serve(listener, cloned, TOKEN.into()).await.unwrap() });
    (app, url, server)
}
async fn query(url: &str) -> reqwest::Response {
    reqwest::Client::new()
        .post(format!("{url}/knowledge/search"))
        .bearer_auth(TOKEN)
        .json(&RetrievalQuery::new("no lexical overlap"))
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn live_generation_updates_without_restart_and_stale_query_never_spends() {
    let (dir, mut cfg, calls, provider) = setup(Some(3), false).await;
    cfg.retrieval.incremental_index = true;
    cfg.retrieval.live_index = true;
    cfg.retrieval.mode = RetrievalMode::Hybrid;
    cfg.retrieval
        .embedding
        .as_mut()
        .unwrap()
        .max_total_cost_micros = 100;
    build(&cfg).await.unwrap();
    let (_app, url, server) = host(cfg.clone()).await;
    let other_dir = tempfile::tempdir().unwrap();
    let mut other_cfg = cfg.clone();
    other_cfg.state_dir = other_dir.path().into();
    let (_other, other_url, other_server) = host(other_cfg).await;
    let setup = |url: String| async move {
        reqwest::Client::new()
            .get(format!("{url}/setup"))
            .bearer_auth(TOKEN)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()["active_tools"]
            .clone()
    };
    assert_ne!(
        setup(url.clone()).await,
        setup(other_url).await,
        "live retrieval must bind the dataset as well as model policy"
    );
    other_server.abort();
    assert_eq!(query(&url).await.status(), 200);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let store = FileCorpusStore::new(dir.path().join("knowledge"));
    store.remove("policy", Some(1)).await.unwrap();
    assert_ne!(query(&url).await.status(), 200);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let binding = retrieval::index_status(&cfg).await.unwrap()["configuration_binding"]
        .as_str()
        .unwrap()
        .to_owned();
    let receipt = retrieval::update_index(&cfg, 2, &binding).await.unwrap();
    assert_eq!(receipt["restart_required"], false);
    let empty = query(&url).await.json::<Value>().await.unwrap();
    assert!(empty["hits"].as_array().unwrap().is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 2); // Empty tombstone costs nothing.
    ingest(
        &store,
        Document {
            id: "restored".into(),
            title: "Restored".into(),
            source: "fixture:restored".into(),
            text: "A restored source has the same explicit vector space.".into(),
            metadata: Default::default(),
        },
        &WindowChunker::default(),
        Some(2),
    )
    .await
    .unwrap();
    retrieval::update_index(&cfg, 3, &binding).await.unwrap();
    let restored = query(&url).await.json::<Value>().await.unwrap();
    assert_eq!(restored["hits"][0]["chunk"]["document_id"], "restored");
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    server.abort();
    provider.abort();
}

#[tokio::test]
async fn fixed_source_sync_updates_deletes_and_refuses_unowned_or_manually_changed_ids() {
    let (dir, mut cfg, calls, provider) = setup(Some(3), false).await;
    cfg.retrieval.incremental_index = true;
    cfg.retrieval
        .embedding
        .as_mut()
        .unwrap()
        .max_total_cost_micros = 100;
    build(&cfg).await.unwrap();
    let path = dir.path().join("fixed-source.md");
    std::fs::write(&path, "Version one of the approved local policy.").unwrap();
    let manifest = retrieval::SourceSyncManifest {
        version: 1,
        update_index: true,
        sources: vec![retrieval::LocalSourceGrant {
            id: "synced".into(),
            title: "Synced policy".into(),
            path: path.clone(),
            delete_when_missing: true,
        }],
    };
    let first = retrieval::sync_sources(&cfg, &manifest).await.unwrap();
    assert_eq!(first["operations"], 1);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let unchanged = retrieval::sync_sources(&cfg, &manifest).await.unwrap();
    assert_eq!(unchanged["operations"], 0);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    std::fs::write(&path, "Version two of the approved local policy.").unwrap();
    retrieval::sync_sources(&cfg, &manifest).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    // Removing this exact owned test file is the authorized deletion signal.
    std::fs::remove_file(&path).unwrap();
    let deleted = retrieval::sync_sources(&cfg, &manifest).await.unwrap();
    assert_eq!(deleted["owned_sources"], 0);
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    std::fs::write(&path, "Version three, after deletion.").unwrap();
    retrieval::sync_sources(&cfg, &manifest).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    let store = FileCorpusStore::new(dir.path().join("knowledge"));
    let mut current = store.snapshot().await.unwrap();
    let mut manual = current.documents.remove("synced").unwrap();
    manual.text = "Manual owner edit".into();
    ingest(
        &store,
        manual,
        &WindowChunker::default(),
        Some(current.revision),
    )
    .await
    .unwrap();
    assert!(retrieval::sync_sources(&cfg, &manifest)
        .await
        .unwrap_err()
        .to_string()
        .contains("manually modified"));
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    // A different manifest cannot adopt the old journal's authority.
    let mut foreign = manifest;
    foreign.sources[0].id = "policy".into();
    assert!(retrieval::sync_sources(&cfg, &foreign).await.is_err());
    provider.abort();
}

#[tokio::test]
async fn explicit_legacy_generation_migration_is_zero_model_and_refuses_stale_or_downgrade() {
    let (_dir, mut cfg, calls, provider) = setup(Some(3), false).await;
    build(&cfg).await.unwrap();
    cfg.retrieval.incremental_index = true;
    let binding = retrieval::index_status(&cfg).await.unwrap()["configuration_binding"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(retrieval::migrate_generation(&cfg, 0, &binding)
        .await
        .is_err());
    assert!(retrieval::migrate_generation(&cfg, 1, "wrong-binding")
        .await
        .is_err());
    let result = retrieval::migrate_generation(&cfg, 1, &binding)
        .await
        .unwrap();
    assert_eq!(result["model_calls"], 0);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(retrieval::migrate_generation(&cfg, 1, &binding)
        .await
        .is_err());
    cfg.retrieval.incremental_index = false;
    assert!(build(&cfg).await.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    provider.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn separate_process_generation_migration_and_complete_backup_rollback_preserve_unknown_spend_and_source_audit(
) {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    fn files(root: &Path, at: &Path, result: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in std::fs::read_dir(at).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files(root, &path, result);
            } else {
                result.insert(
                    path.strip_prefix(root).unwrap().to_owned(),
                    std::fs::read(path).unwrap(),
                );
            }
        }
    }
    let (dir, cfg, calls, provider) = setup(None, false).await;
    build(&cfg).await.unwrap(); // Real loopback response with unknown usage retained.
    let source = dir.path().join("fixed-source.md");
    std::fs::write(&source, "A retained document before storage migration.").unwrap();
    let manifest = retrieval::SourceSyncManifest {
        version: 1,
        update_index: false,
        sources: vec![retrieval::LocalSourceGrant {
            id: "synced".into(),
            title: "Synced".into(),
            path: source.clone(),
            delete_when_missing: false,
        }],
    };
    retrieval::sync_sources(&cfg, &manifest).await.unwrap();
    let status = retrieval::source_sync_status(&cfg).await.unwrap();
    retrieval::migrate_source_authorization(
        &cfg,
        &retrieval::SourceAuthorizationPlan {
            version: 1,
            expected_journal_binding: status["journal_binding"].as_str().unwrap().into(),
            expected_corpus_revision: 2,
            previous_manifest: manifest,
            new_manifest: retrieval::SourceSyncManifest {
                version: 1,
                update_index: false,
                sources: vec![],
            },
            retain_revoked_documents: true,
            note: "Retain source authorization audit through storage migration and rollback".into(),
        },
    )
    .await
    .unwrap();
    build(&cfg).await.unwrap(); // The complete legacy index binds both documents.
    let mut next = cfg.clone();
    next.retrieval.incremental_index = true;
    let old_path = dir.path().join("old-config.json");
    let new_path = dir.path().join("new-config.json");
    std::fs::write(&old_path, serde_json::to_vec(&cfg).unwrap()).unwrap();
    std::fs::write(&new_path, serde_json::to_vec(&next).unwrap()).unwrap();
    let old_status = retrieval::index_status(&cfg).await.unwrap();
    assert_eq!(
        old_status["embedding_spend"]["reserved_or_unknown_micros"],
        20
    );
    let new_binding = retrieval::index_status(&next).await.unwrap()["configuration_binding"]
        .as_str()
        .unwrap()
        .to_owned();
    let old_binding = old_status["configuration_binding"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut backup = BTreeMap::new();
    files(dir.path(), dir.path(), &mut backup);
    let retained_backup = tempfile::tempdir().unwrap();
    for (name, bytes) in &backup {
        let path = retained_backup.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    if let AppProvider::Openai { key_env, .. } = &cfg.retrieval.embedding.as_ref().unwrap().provider
    {
        std::env::remove_var(key_env);
    }
    let invoke = |config: &Path, command: &str, binding: &str| {
        std::process::Command::new(env!("CARGO_BIN_EXE_taskloom"))
            .arg("--config")
            .arg(config)
            .arg(command)
            .arg("2")
            .arg(binding)
            .output()
            .unwrap()
    };
    let migrated = invoke(&new_path, "index-migrate-generation", &new_binding);
    assert!(
        migrated.status.success(),
        "{}",
        String::from_utf8_lossy(&migrated.stderr)
    );
    let receipt: Value = serde_json::from_slice(&migrated.stdout).unwrap();
    assert_eq!(receipt["model_calls"], 0);
    let mut after = BTreeMap::new();
    files(dir.path(), dir.path(), &mut after);
    let index = PathBuf::from("retrieval/index.json");
    assert_ne!(after[&index], backup[&index]);
    assert_eq!(
        after.keys().collect::<Vec<_>>(),
        backup.keys().collect::<Vec<_>>()
    );
    for (name, bytes) in &backup {
        if name != &index {
            assert_eq!(
                &after[name], bytes,
                "migration changed non-index state: {name:?}"
            );
        }
    }
    assert!(
        !invoke(&old_path, "index-build", &old_binding)
            .status
            .success(),
        "configuration downgrade cannot overwrite a generation"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    // No writes or paid requests occurred after the backup. Restore the whole
    // retained backup in this stopped, test-owned directory, never just index.
    for name in backup.keys() {
        std::fs::copy(retained_backup.path().join(name), dir.path().join(name)).unwrap();
    }
    let cold = std::process::Command::new(env!("CARGO_BIN_EXE_taskloom"))
        .arg("--config")
        .arg(&old_path)
        .arg("index-status")
        .output()
        .unwrap();
    assert!(cold.status.success());
    let restored: Value = serde_json::from_slice(&cold.stdout).unwrap();
    assert_eq!(restored["index_binding"], old_status["index_binding"]);
    assert_eq!(restored["embedding_spend"], old_status["embedding_spend"]);
    assert_eq!(
        retrieval::source_sync_status(&cfg).await.unwrap()["authorization_changes"],
        1
    );
    let mut final_files = BTreeMap::new();
    files(dir.path(), dir.path(), &mut final_files);
    assert_eq!(final_files, backup);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    provider.abort();
}

#[tokio::test]
async fn automatic_source_update_retains_unknown_and_stops_before_repeated_paid_attempt() {
    let (dir, mut cfg, calls, provider) = setup_fail_after_first(Some(3), false, true).await;
    cfg.retrieval.incremental_index = true;
    build(&cfg).await.unwrap();
    let path = dir.path().join("synced.md");
    std::fs::write(
        &path,
        "Approved source update whose embedding response will time out.",
    )
    .unwrap();
    let manifest = retrieval::SourceSyncManifest {
        version: 1,
        update_index: true,
        sources: vec![retrieval::LocalSourceGrant {
            id: "synced".into(),
            title: "Synced".into(),
            path,
            delete_when_missing: false,
        }],
    };
    assert!(retrieval::sync_sources(&cfg, &manifest).await.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let before = retrieval::index_status(&cfg).await.unwrap();
    assert_eq!(before["corpus_revision"], 2);
    assert!(!before["pending_update"].is_null());
    let source_status = retrieval::source_sync_status(&cfg).await.unwrap();
    let journal_path = dir.path().join("retrieval/sources.json");
    let journal_before = std::fs::read(&journal_path).unwrap();
    let change = retrieval::SourceAuthorizationPlan {
        version: 1,
        expected_journal_binding: source_status["journal_binding"].as_str().unwrap().into(),
        expected_corpus_revision: 2,
        previous_manifest: manifest.clone(),
        new_manifest: retrieval::SourceSyncManifest {
            version: 1,
            sources: vec![],
            update_index: false,
        },
        retain_revoked_documents: true,
        note: "Do not use source revocation to erase an unknown paid attempt".into(),
    };
    assert!(retrieval::migrate_source_authorization(&cfg, &change)
        .await
        .unwrap_err()
        .to_string()
        .contains("unknown incremental"));
    assert_eq!(std::fs::read(&journal_path).unwrap(), journal_before);
    assert!(retrieval::sync_sources(&cfg, &manifest)
        .await
        .unwrap_err()
        .to_string()
        .contains("pending/unknown"));
    let after = retrieval::index_status(&cfg).await.unwrap();
    assert_eq!(before["corpus_revision"], after["corpus_revision"]);
    assert_eq!(before["embedding_spend"], after["embedding_spend"]);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    provider.abort();
}

#[tokio::test]
async fn semantic_lexical_admission_uses_enabled_fields_and_reserves_only_dispatched_queries() {
    let (_dir, mut cfg, calls, provider) = setup(Some(3), false).await;
    build(&cfg).await.unwrap();
    let original = retrieval::index_status(&cfg).await.unwrap()["index_binding"].clone();
    cfg.retrieval.mode = RetrievalMode::Hybrid;
    cfg.retrieval.require_semantic_match = true;
    cfg.retrieval.semantic_min_lexical_terms = 2;
    let status = retrieval::index_status(&cfg).await.unwrap();
    assert_eq!(status["index_binding"], original);
    assert_eq!(status["index_valid"], true);
    let (_app, url, server) = host(cfg.clone()).await;
    for (text, expected) in [("writes writes", 0), ("Interrupted policy", 1)] {
        let response = reqwest::Client::new()
            .post(format!("{url}/knowledge/search"))
            .bearer_auth(TOKEN)
            .json(&RetrievalQuery::new(text))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(
            response.json::<Value>().await.unwrap()["hits"]
                .as_array()
                .unwrap()
                .len(),
            expected
        );
    }
    assert_eq!(calls.load(Ordering::SeqCst), 2); // build plus admitted query
    assert_eq!(
        retrieval::index_status(&cfg).await.unwrap()["embedding_spend"]["requests"],
        2
    );
    provider.abort();
    server.abort();
}

#[tokio::test]
async fn explicit_index_then_hybrid_operator_and_model_share_frozen_binding() {
    let (_dir, mut cfg, calls, provider) = setup(Some(3), false).await;
    let initial = retrieval::index_status(&cfg).await.unwrap();
    assert_eq!(initial["index_present"], false);
    assert!(
        retrieval::build_index(&cfg, 0, initial["configuration_binding"].as_str().unwrap())
            .await
            .is_err()
    );
    assert!(retrieval::build_index(&cfg, 1, "stale-config")
        .await
        .is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let (_lexical, lexical_url, lexical_server) = host(cfg.clone()).await;
    let response = reqwest::Client::new()
        .post(format!("{lexical_url}/retrieval/index"))
        .bearer_auth(TOKEN)
        .json(&json!({"expected_revision":1,"expected_binding":initial["configuration_binding"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.json::<Value>().await.unwrap()["restart_required"],
        true
    );
    lexical_server.abort();
    cfg.retrieval.mode = RetrievalMode::Hybrid;
    let (app, url, server) = host(cfg.clone()).await;
    let response = query(&url).await;
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.json::<Value>().await.unwrap()["hits"][0]["chunk"]["document_id"],
        "policy"
    );
    app.start("native-loop-fixture", "no lexical overlap")
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while app.job("native-loop-fixture").unwrap().active {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 3); // index + operator + native tool
    let state = app.inspect("native-loop-fixture").await.unwrap();
    let cap: Value = reqwest::Client::new()
        .get(format!("{url}/research/capabilities"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(state.config.tools[0]
        .description
        .contains(cap["retrieval_binding"].as_str().unwrap()));
    let status = retrieval::index_status(&cfg).await.unwrap();
    assert_eq!(status["embedding_spend"]["settled_micros"], 9);
    assert_eq!(status["embedding_spend"]["reserved_or_unknown_micros"], 0);
    assert!(app.verified_report("native-loop-fixture").await.is_ok());
    // Changing sources invalidates active and reopened indexes before payment.
    app.corpus.remove("policy", Some(1)).await.unwrap();
    assert_eq!(query(&url).await.status(), 400);
    assert!(Application::open(cfg).await.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    provider.abort();
    server.abort();
}

#[tokio::test]
async fn missing_usage_and_restart_keep_reservations_until_cap_blocks_dispatch() {
    let (_dir, mut cfg, calls, provider) = setup(None, false).await;
    cfg.retrieval
        .embedding
        .as_mut()
        .unwrap()
        .max_total_cost_micros = 20;
    build(&cfg).await.unwrap();
    cfg.retrieval.mode = RetrievalMode::Hybrid;
    let (_app, url, server) = host(cfg.clone()).await;
    assert_eq!(query(&url).await.status(), 200);
    server.abort();
    let (_app, url, server) = host(cfg.clone()).await;
    assert_eq!(query(&url).await.status(), 400);
    let status = retrieval::index_status(&cfg).await.unwrap();
    assert_eq!(status["embedding_spend"]["reserved_or_unknown_micros"], 20);
    assert_eq!(status["embedding_spend"]["usage_reported_requests"], 0);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    provider.abort();
    server.abort();
}

#[tokio::test]
async fn timeout_is_not_retried_and_reservation_survives_failed_build() {
    let (_dir, cfg, calls, provider) = setup(Some(3), true).await;
    assert!(build(&cfg).await.is_err());
    let status = retrieval::index_status(&cfg).await.unwrap();
    assert_eq!(status["index_present"], false);
    assert_eq!(status["embedding_spend"]["reserved_or_unknown_micros"], 10);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    provider.abort();
}

#[tokio::test]
async fn reported_cost_overrun_blocks_future_requests_including_after_restart() {
    let (_dir, cfg, calls, provider) = setup(Some(11), false).await;
    assert!(build(&cfg).await.is_err());
    assert!(build(&cfg).await.is_err());
    let status = retrieval::index_status(&cfg).await.unwrap();
    assert_eq!(status["embedding_spend"]["settled_micros"], 11);
    assert_eq!(status["embedding_spend"]["overrun"], true);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    provider.abort();
}

#[tokio::test]
async fn validation_explanation_and_index_auth_do_not_load_credentials_or_dispatch() {
    let (_dir, mut cfg, calls, provider) = setup(Some(3), false).await;
    if let AppProvider::Openai { key_env, .. } =
        &mut cfg.retrieval.embedding.as_mut().unwrap().provider
    {
        *key_env = "TASKLOOM_TEST_EMBED_NONEXISTENT_CREDENTIAL".into();
    }
    cfg.retrieval
        .lexical
        .query_aliases
        .insert("restart".into(), vec!["reconciliation".into()]);
    cfg.retrieval.lexical.stop_words.insert("the".into());
    cfg.retrieval.exact_identifiers = true;
    cfg.retrieval.query_prefix = "Instruct: Retrieve supporting evidence.\nQuery: ".into();
    cfg.retrieval.require_semantic_match = true;
    let (_app, url, server) = host(cfg.clone()).await;
    let client = reqwest::Client::new();
    assert_eq!(
        client
            .post(format!("{url}/retrieval/index"))
            .json(&json!({"expected_revision":1,"expected_binding":"bad"}))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let response = client
        .post(format!("{url}/retrieval/validate"))
        .bearer_auth(TOKEN)
        .json(&cfg.retrieval)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.json::<Value>().await.unwrap()["applied"], false);
    let response = client
        .post(format!("{url}/retrieval/explain"))
        .bearer_auth(TOKEN)
        .json(&RetrievalQuery::new("restart"))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(response["lexical_query"], "restart reconciliation");
    assert_eq!(
        response["embedding_query"],
        "Instruct: Retrieve supporting evidence.\nQuery: restart"
    );
    assert_eq!(response["require_semantic_match"], true);
    assert_eq!(
        response["lexical_terms"],
        json!(["reconciliation", "restart"])
    );
    let absent = client
        .post(format!("{url}/knowledge/search"))
        .bearer_auth(TOKEN)
        .json(&RetrievalQuery::new("the unregistered ABC123456 operation"))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(absent["hits"].as_array().unwrap().is_empty());
    let response = client
        .post(format!("{url}/knowledge/search"))
        .bearer_auth(TOKEN)
        .json(&RetrievalQuery::new("restart"))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(response["hits"][0]["chunk"]["document_id"], "policy");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    provider.abort();
    server.abort();
}

#[tokio::test]
async fn changed_document_context_refuses_old_index_before_provider_dispatch_and_rebuilds_explicitly(
) {
    let (_dir, mut cfg, calls, provider) = setup(Some(3), false).await;
    build(&cfg).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    cfg.retrieval.mode = RetrievalMode::Hybrid;
    let legacy_binding = retrieval::index_status(&cfg).await.unwrap()["index_binding"].clone();
    cfg.retrieval.embedding_document_context = true;
    assert_eq!(
        retrieval::index_status(&cfg).await.unwrap()["index_valid"],
        false
    );
    assert!(Application::open(cfg.clone()).await.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    cfg.retrieval.mode = RetrievalMode::Lexical;
    build(&cfg).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    cfg.retrieval.mode = RetrievalMode::Hybrid;
    let status = retrieval::index_status(&cfg).await.unwrap();
    assert_eq!(status["index_valid"], true);
    assert_ne!(status["index_binding"], legacy_binding);
    let app = Application::open(cfg).await.unwrap();
    drop(app);
    provider.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn separate_cli_processes_cannot_spend_the_same_remaining_reservation() {
    let (dir, mut cfg, calls, provider) = setup(None, false).await;
    cfg.retrieval
        .embedding
        .as_mut()
        .unwrap()
        .max_total_cost_micros = 20;
    build(&cfg).await.unwrap(); // ten reserved, ten remaining
    cfg.retrieval.mode = RetrievalMode::Hybrid;
    let path = dir.path().join("config.json");
    std::fs::write(&path, serde_json::to_vec(&cfg).unwrap()).unwrap();
    let launch = || async {
        tokio::process::Command::new(env!("CARGO_BIN_EXE_taskloom"))
            .arg("--config")
            .arg(&path)
            .arg("search")
            .arg("no lexical overlap")
            .kill_on_drop(true)
            .output()
            .await
            .unwrap()
    };
    let (first, second) = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        tokio::join!(launch(), launch())
    })
    .await
    .unwrap();
    assert_ne!(first.status.success(), second.status.success());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let status = retrieval::index_status(&cfg).await.unwrap();
    assert_eq!(status["embedding_spend"]["requests"], 2);
    assert_eq!(status["embedding_spend"]["reserved_or_unknown_micros"], 20);
    provider.abort();
}
