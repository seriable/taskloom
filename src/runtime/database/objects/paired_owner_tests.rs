use super::*;
use serde_json::{json, Value};

async fn setup() -> (
    tempfile::TempDir,
    SqlDatabase,
    SqlObjectStore,
    SqlObjectLease,
    SqlObjectLease,
) {
    let dir = tempfile::tempdir().unwrap();
    let db = SqlDatabase::sqlite(
        dir.path().join("paired-owners.sqlite"),
        DatabaseOptions::default(),
    )
    .await
    .unwrap();
    db.migrate().await.unwrap();
    let objects = db.objects(DatabaseNamespace::new("paired-owner-test", "project").unwrap());
    let source = objects.acquire("local-source-sync").await.unwrap();
    let index = objects.acquire("embedding-index").await.unwrap();
    source.save(&json!({"review":1})).await.unwrap();
    (dir, db, objects, source, index)
}

#[tokio::test]
async fn fenced_peer_prevents_journal_commit_without_losing_the_other_owner() {
    let (_dir, db, objects, source, index) = setup().await;
    sqlx::query("UPDATE taskloom_leases SET epoch=epoch+1 WHERE namespace=$1 AND family=$2 AND object_id=$3")
        .bind(&index.0.key.namespace.0).bind(index.0.key.family).bind(&index.0.key.id)
        .execute(&db.0.pool).await.unwrap();
    assert!(source
        .save_with_peer(&json!({"review":2}), &index)
        .await
        .is_err());
    assert_eq!(
        objects.load::<Value>("local-source-sync").await.unwrap(),
        Some(json!({"review":1}))
    );
    source.verify_ownership().await.unwrap();
    assert!(index.verify_ownership().await.is_err());
    drop((source, index));
    db.close().await;
}

#[tokio::test]
async fn paired_transition_refuses_foreign_scope_and_an_expired_writer() {
    let (_dir, db, objects, source, index) = setup().await;
    let other = db.objects(DatabaseNamespace::new("paired-owner-test", "other").unwrap());
    let foreign = other.acquire("embedding-index").await.unwrap();
    assert!(source
        .save_with_peer(&json!({"review":2}), &foreign)
        .await
        .is_err());
    sqlx::query(
        "UPDATE taskloom_leases SET expires_ms=0 WHERE namespace=$1 AND family=$2 AND object_id=$3",
    )
    .bind(&source.0.key.namespace.0)
    .bind(source.0.key.family)
    .bind(&source.0.key.id)
    .execute(&db.0.pool)
    .await
    .unwrap();
    assert!(source
        .save_with_peer(&json!({"review":2}), &index)
        .await
        .is_err());
    assert_eq!(
        objects.load::<Value>("local-source-sync").await.unwrap(),
        Some(json!({"review":1}))
    );
    index.verify_ownership().await.unwrap();
    drop((source, index, foreign));
    db.close().await;
}

#[tokio::test]
async fn reverse_object_order_commits_under_the_same_two_live_owners() {
    let (_dir, db, objects, source, index) = setup().await;
    let a = json!({"review":2});
    let b = json!({"generation":1});
    let (first, second) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(
            source.save_with_peer(&a, &index),
            index.save_with_peer(&b, &source)
        )
    })
    .await
    .unwrap();
    first.unwrap();
    second.unwrap();
    assert_eq!(
        objects.load::<Value>("local-source-sync").await.unwrap(),
        Some(a)
    );
    assert_eq!(
        objects.load::<Value>("embedding-index").await.unwrap(),
        Some(b)
    );
    drop((source, index));
    db.close().await;
}
