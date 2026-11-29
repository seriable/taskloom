#![cfg(feature = "database")]
//! Real PostgreSQL + pgvector controls; vectors are deterministic protocol data.
use futures_util::future::BoxFuture;
use sqlx::{
    postgres::{PgConnectOptions, PgPoolOptions},
    Row,
};
use std::str::FromStr;
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};
use taskloom::runtime::{rag::*, RuntimeError};

#[derive(Default)]
struct FixtureModel(AtomicUsize);
impl EmbeddingModel for FixtureModel {
    fn identity(&self) -> String {
        "pgvector-protocol-fixture-v1".into()
    }
    fn embed<'a>(
        &'a self,
        texts: &'a [String],
    ) -> BoxFuture<'a, Result<EmbeddingBatch, RuntimeError>> {
        Box::pin(async move {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(EmbeddingBatch {
                identity: self.identity(),
                vectors: texts
                    .iter()
                    .map(|text| {
                        if text.contains("alpha") {
                            vec![1., 0.]
                        } else {
                            vec![0., 1.]
                        }
                    })
                    .collect(),
            })
        })
    }
}
fn config(namespace: String) -> PgvectorConfig {
    PgvectorConfig {
        url_env: "TASKLOOM_TEST_PGVECTOR_URL".into(),
        namespace,
        index_name: "reviewed-index';DROP TABLE example;--".into(),
        timeout_ms: 10000,
        max_connections: 4,
        max_points: 10000,
        max_dimensions: 4096,
    }
}
async fn corpus() -> (
    tempfile::TempDir,
    FileCorpusStore,
    CorpusSnapshot,
    Arc<FixtureModel>,
    EmbeddingIndex,
) {
    let dir = tempfile::tempdir().unwrap();
    let store = FileCorpusStore::new(dir.path());
    for (revision, id, text) in [
        (0, "alpha", "alpha policy is local original evidence."),
        (1, "beta", "beta policy remains a separate source."),
    ] {
        ingest(
            &store,
            Document {
                id: id.into(),
                title: id.into(),
                source: format!("fixture:{id}"),
                text: text.into(),
                metadata: BTreeMap::new(),
            },
            &WindowChunker::default(),
            Some(revision),
        )
        .await
        .unwrap();
    }
    let snapshot = store.snapshot().await.unwrap();
    let model = Arc::new(FixtureModel::default());
    let index = EmbeddingIndex::build(&snapshot, model.as_ref())
        .await
        .unwrap();
    (dir, store, snapshot, model, index)
}
async fn cleanup(pool: &sqlx::PgPool, namespace: &str) {
    sqlx::query("DELETE FROM public.taskloom_pgvector_active WHERE namespace=$1")
        .bind(namespace)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM public.taskloom_pgvector_generations WHERE namespace=$1")
        .bind(namespace)
        .execute(pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn pgvector_static_config_and_local_input_checks_do_not_connect_or_embed() {
    let cfg = config("host-fixed".into());
    cfg.validate().unwrap();
    let pool = PgPoolOptions::new()
        .connect_lazy("postgresql://127.0.0.1:9/never-contact")
        .unwrap();
    let client = PgvectorClient::with_pool(cfg.clone(), pool).unwrap();
    let (_dir, _store, snapshot, model, mut index) = corpus().await;
    let planned = client
        .generation_binding(&snapshot, Some(&index), &model.identity())
        .unwrap();
    assert_eq!(planned.len(), 64);
    let calls = model.0.load(Ordering::SeqCst);
    assert!(client
        .generation_binding(&snapshot, None, &model.identity())
        .is_err());
    index.model_identity = "other-model".into();
    assert!(client
        .generation_binding(&snapshot, Some(&index), &model.identity())
        .is_err());
    assert_eq!(model.0.load(Ordering::SeqCst), calls);
    let mut invalid = cfg;
    invalid.url_env = "DATABASE_URL;command".into();
    assert!(invalid.validate().is_err());
}

#[tokio::test]
#[ignore = "requires explicitly owned PostgreSQL + public pgvector extension TASKLOOM_TEST_PGVECTOR_URL; run separately"]
async fn postgres_generation_cas_isolation_local_truth_delete_clear_and_reconciliation() {
    let namespace = format!("pgvector-fixture-{}';SELECT1;--", uuid::Uuid::new_v4());
    let cfg = config(namespace.clone());
    let client = Arc::new(PgvectorClient::connect(cfg.clone()).await.unwrap());
    client.bootstrap().await.unwrap();
    assert!(client.active().await.unwrap().is_none());
    let dsn = std::env::var("TASKLOOM_TEST_PGVECTOR_URL").expect("explicit fixture environment");
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&dsn)
        .await
        .unwrap();
    let (_dir, store, snapshot, model, index) = corpus().await;
    let planned = client
        .generation_binding(&snapshot, Some(&index), &model.identity())
        .unwrap();
    let first = client
        .publish(&snapshot, Some(&index), &model.identity(), None)
        .await
        .unwrap();
    assert_eq!(first.active().revision, 1);
    assert_eq!(first.active().generation_binding, planned);
    let retriever = PgvectorRetriever::new(
        client.clone(),
        first.clone(),
        model.clone(),
        &snapshot,
        Some(index.clone()),
        0.0,
    )
    .unwrap();
    let result = search(&store, &retriever, &RetrievalQuery::new("alpha"))
        .await
        .unwrap();
    assert_eq!(result.hits.len(), 1);
    assert_eq!(
        result.hits[0].chunk.text,
        "alpha policy is local original evidence."
    );
    assert_eq!(model.0.load(Ordering::SeqCst), 2); // one corpus batch + one query
    assert!(client
        .publish(&snapshot, Some(&index), &model.identity(), None)
        .await
        .is_err());
    let other_ns = format!("pgvector-other-{}", uuid::Uuid::new_v4());
    let other =
        Arc::new(PgvectorClient::with_pool(config(other_ns.clone()), pool.clone()).unwrap());
    assert!(PgvectorRetriever::new(
        other.clone(),
        first.clone(),
        model.clone(),
        &snapshot,
        Some(index.clone()),
        0.0
    )
    .is_err());
    let other_receipt = other
        .publish(&snapshot, Some(&index), &model.identity(), None)
        .await
        .unwrap();
    assert_ne!(
        other_receipt.active().generation_binding,
        first.active().generation_binding
    );
    // A remote vector can only nominate a local ID. It cannot substitute text.
    sqlx::query("INSERT INTO public.taskloom_pgvector_points(namespace,index_name,generation_binding,chunk_id,embedding) VALUES($1,$2,$3,'foreign-source','[1,0]'::public.vector)").bind(&namespace).bind(&cfg.index_name).bind(&planned).execute(&pool).await.unwrap();
    assert!(client
        .search(&snapshot, Some(&index), first.active(), &[1., 0.], 20, 0.0)
        .await
        .is_err());
    sqlx::query("DELETE FROM public.taskloom_pgvector_points WHERE namespace=$1 AND index_name=$2 AND chunk_id='foreign-source'").bind(&namespace).bind(&cfg.index_name).execute(&pool).await.unwrap();
    let deleted = store.remove("beta", Some(2)).await.unwrap();
    let update = index
        .update_incremental(&snapshot, &deleted, model.as_ref())
        .await
        .unwrap();
    let reduced_index = update.index.unwrap();
    let second = client
        .publish(
            &deleted,
            Some(&reduced_index),
            &model.identity(),
            Some(first.active()),
        )
        .await
        .unwrap();
    assert_eq!(second.active().revision, 2);
    assert_eq!(second.active().points, 1);
    let calls = model.0.load(Ordering::SeqCst);
    assert!(retriever
        .retrieve(&snapshot, &RetrievalQuery::new("alpha"))
        .await
        .is_err());
    assert_eq!(
        model.0.load(Ordering::SeqCst),
        calls,
        "stale pointer must reject before paid query embedding"
    );
    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM public.taskloom_pgvector_points WHERE namespace=$1 AND index_name=$2",
    )
    .bind(&namespace)
    .bind(&cfg.index_name)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(rows, 1);
    let empty = store.remove("alpha", Some(3)).await.unwrap();
    let identity = model.identity();
    let (restore, clear) = tokio::join!(
        client.publish(&snapshot, Some(&index), &identity, Some(second.active())),
        client.publish(&empty, None, &identity, Some(second.active()))
    );
    assert_eq!(
        usize::from(restore.is_ok()) + usize::from(clear.is_ok()),
        1,
        "same expected revision has exactly one publisher"
    );
    let current = client.active().await.unwrap().unwrap();
    assert_eq!(current.revision, 3);
    let cleared = client
        .publish(&empty, None, &identity, Some(&current))
        .await
        .unwrap();
    assert_eq!(cleared.active().revision, 4);
    assert_eq!(cleared.active().points, 0);
    let empty_reader = PgvectorRetriever::new(
        client.clone(),
        cleared.clone(),
        model.clone(),
        &empty,
        None,
        0.0,
    )
    .unwrap();
    assert!(empty_reader
        .retrieve(&empty, &RetrievalQuery::new("anything"))
        .await
        .unwrap()
        .is_empty());
    assert_eq!(model.0.load(Ordering::SeqCst), calls);
    let restored = client
        .publish(&snapshot, Some(&index), &identity, Some(cleared.active()))
        .await
        .unwrap();
    assert_eq!(restored.active().revision, 5);
    assert_eq!(
        restored.active().generation_binding,
        first.active().generation_binding
    );
    assert!(
        client
            .verify_active(&snapshot, Some(&index), first.active())
            .await
            .is_err(),
        "revision blocks A-B-A stale receipts"
    );
    // Discard the application receipt to model a lost host acknowledgement.
    // This is not claimed as a TCP commit-ACK fault injection.
    drop(restored);
    let reopened = PgvectorClient::connect(cfg.clone()).await.unwrap();
    let receipt = reopened
        .reconcile(&snapshot, Some(&index), &identity, &planned)
        .await
        .unwrap();
    assert_eq!(receipt.active().revision, 5);
    assert!(reopened
        .reconcile(&snapshot, Some(&index), &identity, "different-plan")
        .await
        .is_err());
    let row=sqlx::query("SELECT count(*) AS n FROM public.taskloom_pgvector_points WHERE namespace=$1 AND index_name=$2").bind(&namespace).bind(&cfg.index_name).fetch_one(&pool).await.unwrap();
    assert_eq!(row.get::<i64, _>("n"), 2);
    cleanup(&pool, &namespace).await;
    cleanup(&pool, &other_ns).await;
    reopened.close().await;
    client.close().await;
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires explicitly owned administrative PostgreSQL TASKLOOM_TEST_PGVECTOR_URL; creates/drops one uniquely named fixture database"]
async fn postgres_bootstrap_requires_preinstalled_extension_and_connect_runs_no_ddl() {
    let dsn = std::env::var("TASKLOOM_TEST_PGVECTOR_URL").expect("explicit fixture URL");
    let admin = PgPoolOptions::new()
        .max_connections(2)
        .connect(&dsn)
        .await
        .unwrap();
    let name = format!("taskloom_pgvector_noext_{}", uuid::Uuid::new_v4().simple());
    assert!(name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'));
    sqlx::query(&format!("CREATE DATABASE {name}"))
        .execute(&admin)
        .await
        .unwrap();
    let options = PgConnectOptions::from_str(&dsn).unwrap().database(&name);
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect_with(options)
        .await
        .unwrap();
    let client = PgvectorClient::with_pool(
        config(format!("noext-{}", uuid::Uuid::new_v4())),
        pool.clone(),
    )
    .unwrap();
    let before:i64=sqlx::query_scalar("SELECT count(*) FROM pg_catalog.pg_tables WHERE schemaname='public' AND tablename LIKE 'taskloom_pgvector_%'").fetch_one(&pool).await.unwrap();
    assert_eq!(before, 0);
    assert!(client
        .bootstrap()
        .await
        .unwrap_err()
        .to_string()
        .contains("explicitly installed"));
    let installed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM pg_catalog.pg_extension WHERE extname='vector')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(!installed);
    let after:i64=sqlx::query_scalar("SELECT count(*) FROM pg_catalog.pg_tables WHERE schemaname='public' AND tablename LIKE 'taskloom_pgvector_%'").fetch_one(&pool).await.unwrap();
    assert_eq!(after, 0);
    client.close().await;
    pool.close().await;
    sqlx::query(&format!("DROP DATABASE {name}"))
        .execute(&admin)
        .await
        .unwrap();
    admin.close().await;
}

#[tokio::test]
#[ignore = "requires explicitly owned PostgreSQL+pgvector TASKLOOM_TEST_PGVECTOR_URL; briefly holds a fixture table lock to test transactional cancellation"]
async fn postgres_cancelled_generation_rolls_back_staged_vectors_and_pointer() {
    let namespace = format!("pgvector-rollback-{}", uuid::Uuid::new_v4());
    let mut cfg = config(namespace.clone());
    cfg.timeout_ms = 200;
    let client = PgvectorClient::connect(cfg.clone()).await.unwrap();
    client.bootstrap().await.unwrap();
    let (_dir, store, snapshot, model, index) = corpus().await;
    let first = client
        .publish(&snapshot, Some(&index), &model.identity(), None)
        .await
        .unwrap();
    let changed = store.remove("beta", Some(2)).await.unwrap();
    let updated = index
        .update_incremental(&snapshot, &changed, model.as_ref())
        .await
        .unwrap()
        .index
        .unwrap();
    let dsn = std::env::var("TASKLOOM_TEST_PGVECTOR_URL").unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&dsn)
        .await
        .unwrap();
    let mut lock = pool.begin().await.unwrap();
    // Generation metadata inserts are allowed; its point insert waits here.
    // The SDK timeout must roll back that whole staged transaction.
    sqlx::query("LOCK TABLE public.taskloom_pgvector_points IN SHARE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    assert!(client
        .publish(
            &changed,
            Some(&updated),
            &model.identity(),
            Some(first.active())
        )
        .await
        .is_err());
    lock.rollback().await.unwrap();
    assert_eq!(
        client.active().await.unwrap().as_ref(),
        Some(first.active())
    );
    let generations: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM public.taskloom_pgvector_generations WHERE namespace=$1",
    )
    .bind(&namespace)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(generations, 1);
    let points: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM public.taskloom_pgvector_points WHERE namespace=$1",
    )
    .bind(&namespace)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(points, 2);
    cleanup(&pool, &namespace).await;
    client.close().await;
    pool.close().await;
}
