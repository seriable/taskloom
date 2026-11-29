use super::*;

#[tokio::test(flavor = "current_thread")]
async fn delayed_initial_poll_renews_before_the_existing_lease_expires_600ms() {
    delayed_initial_poll_control(600).await;
}
#[tokio::test(flavor = "current_thread")]
async fn delayed_initial_poll_renews_before_the_existing_lease_expires_700ms() {
    delayed_initial_poll_control(700).await;
}
async fn delayed_initial_poll_control(ttl_ms: u64) {
    let dir = tempfile::tempdir().unwrap();
    let db = SqlDatabase::sqlite(
        dir.path().join("initial-poll.sqlite"),
        DatabaseOptions {
            lease_duration: Duration::from_millis(ttl_ms),
            ..DatabaseOptions::default()
        },
    )
    .await
    .unwrap();
    db.migrate().await.unwrap();
    let objects = db.objects(DatabaseNamespace::new("initial-poll", "project").unwrap());
    let lease = objects.acquire("owned").await.unwrap();
    // Explicit fault injection: prevent the heartbeat's first poll for 3/4
    // of the unchanged TTL. Its first scheduled tick has already passed,
    // but the database lease is still live when this runtime resumes.
    std::thread::sleep(Duration::from_millis(ttl_ms * 3 / 4));
    let renewed = tokio::time::timeout(Duration::from_millis(90), async {
        loop {
            let observed = lease.renewal_observation();
            if observed.successes > 0 || observed.failures > 0 {
                break observed;
            }
            tokio::task::yield_now().await;
        }
    })
    .await;
    assert!(
        renewed.is_ok(),
        "first tick drifted after initial poll: ttl_ms={ttl_ms} observation={:?}",
        lease.renewal_observation()
    );
    let observed = renewed.unwrap();
    assert_eq!(observed.failures, 0, "{observed:?}");
    assert!(observed.last_schedule_lateness_ms.unwrap() >= ttl_ms / 3);
    lease.verify_ownership().await.unwrap();
    drop(lease);
    db.close().await;
}

#[tokio::test(flavor = "current_thread")]
async fn heartbeat_initial_spawn_delay_is_observed_before_any_timer_or_renewal() {
    let dir = tempfile::tempdir().unwrap();
    let db = SqlDatabase::sqlite(
        dir.path().join("spawn-delay.sqlite"),
        DatabaseOptions::default(),
    )
    .await
    .unwrap();
    db.migrate().await.unwrap();
    let objects = db.objects(DatabaseNamespace::new("spawn-delay", "project").unwrap());
    let lease = objects.acquire("owned").await.unwrap();
    // No await after acquire: hold this test-owned current-thread runtime so
    // the newly spawned heartbeat cannot construct its interval yet.
    std::thread::sleep(Duration::from_millis(80));
    tokio::time::timeout(Duration::from_secs(1), async {
        while lease
            .renewal_observation()
            .heartbeat_spawn_delay_ms
            .is_none()
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let observation = lease.renewal_observation();
    assert!(observation.heartbeat_spawn_delay_ms.unwrap() >= 60);
    assert_eq!(
        observation.attempts, 0,
        "initial task delay is not a fabricated timer/SQL attempt"
    );
    assert!(observation.last_schedule_lateness_ms.is_none());
    assert!(observation.last_failure.is_none());
    lease.verify_ownership().await.unwrap();
    drop(lease);
    db.close().await;
}

async fn setup() -> (tempfile::TempDir, SqlDatabase, RecordKey, Arc<Lease>) {
    let dir = tempfile::tempdir().unwrap();
    let db = SqlDatabase::sqlite(
        dir.path().join("private-lease-state.sqlite"),
        DatabaseOptions::default(),
    )
    .await
    .unwrap();
    db.migrate().await.unwrap();
    let key = RecordKey::new(
        DatabaseNamespace::new("private-tenant", "private-project").unwrap(),
        "app_object",
        "private-object",
    )
    .unwrap();
    let lease = db.acquire(key.clone()).await.unwrap();
    // These tests drive a renewal deterministically. Abort only this owned
    // fixture's timer; do not change production TTL/SQL or the legacy TTL tests.
    lease.heartbeat.lock().unwrap().take().unwrap().abort();
    (dir, db, key, lease)
}
async fn renew(lease: &Lease, lateness: Duration) -> Result<(), RuntimeError> {
    super::renew(
        lease.db.clone(),
        lease.key.clone(),
        lease.owner.clone(),
        lease.epoch,
        Arc::clone(&lease.observations),
        lateness,
    )
    .await
}

#[tokio::test]
async fn blocked_pool_renewal_drop_is_not_reported_as_a_sql_failure() {
    let (_dir, db, _key, lease) = setup().await;
    let mut connections = Vec::new();
    for _ in 0..db.0.options.max_connections {
        connections.push(db.0.pool.acquire().await.unwrap());
    }
    let mut pending = Box::pin(renew(&lease, Duration::ZERO));
    assert!(
        tokio::time::timeout(Duration::from_millis(30), &mut pending)
            .await
            .is_err()
    );
    let sample = lease.observations.snapshot();
    assert!(sample.in_flight);
    assert_eq!(sample.recent.last().unwrap().step, RenewalStep::PoolAcquire);
    assert!(sample.recent.last().unwrap().sql_execute_ms.is_none());
    drop(pending);
    let sample = lease.observations.snapshot();
    assert!(!sample.in_flight);
    assert_eq!(sample.dropped_attempts, 1);
    assert_eq!(sample.failures, 0);
    assert_eq!(
        sample.recent.last().unwrap().interrupted_step,
        Some(RenewalStep::PoolAcquire)
    );
    assert!(sample.last_failure.is_none());
    drop(connections);
    drop(lease);
    db.close().await;
}

#[tokio::test]
async fn renewal_history_is_bounded_and_separates_pool_wait_from_execution() {
    let (_dir, db, _key, lease) = setup().await;
    for _ in 0..20 {
        renew(&lease, Duration::ZERO).await.unwrap();
    }
    let observed = lease.observations.snapshot();
    assert_eq!(observed.recent.len(), MAX_RENEWAL_SAMPLES);
    assert_eq!(observed.evicted_samples, 4);
    assert_eq!(observed.recent[0].attempt, 5);
    for sample in &observed.recent {
        assert_eq!(sample.step, RenewalStep::Returned);
        assert!(sample.pool_wait_ms.is_some());
        assert!(sample.sql_execute_ms.is_some());
        assert!(sample.failure.is_none());
    }
    drop(lease);
    db.close().await;
}

#[tokio::test]
async fn dropped_owner_keeps_bounded_samples_without_inventing_current_owner_identity() {
    let (_dir, db, key, lease) = setup().await;
    renew(&lease, Duration::ZERO).await.unwrap();
    let weak = Arc::downgrade(&lease);
    drop(lease);
    assert!(
        weak.upgrade().is_none(),
        "registry must not retain the owner"
    );
    let observed = db.lease_diagnostics(&key, None).await;
    assert!(observed.expected_owner_sha256.is_none());
    assert!(observed.expected_epoch.is_none());
    assert!(observed.locally_known_lost.is_none());
    assert_eq!(observed.local_renewal.unwrap().successes, 1);
    db.close().await;
}

#[tokio::test]
async fn observations_are_hash_only_scoped_and_success_records_duration_without_renewing_on_read() {
    let (_dir, db, key, lease) = setup().await;
    renew(&lease, Duration::from_millis(17)).await.unwrap();
    let first = lease.diagnostics().await;
    let serialized = serde_json::to_string(&first).unwrap();
    for secret in [
        &key.namespace.0,
        key.id.as_str(),
        lease.owner.as_str(),
        "private-tenant",
        "private-project",
        "private-lease-state.sqlite",
    ] {
        assert!(!serialized.contains(secret));
    }
    assert_eq!(first.expected_epoch, Some(lease.epoch));
    assert_eq!(first.object_sha256.len(), 64);
    assert_eq!(first.expected_owner_sha256.as_ref().unwrap().len(), 64);
    let observations = first.local_renewal.as_ref().unwrap();
    assert_eq!(observations.attempts, 1);
    assert_eq!(observations.successes, 1);
    assert_eq!(observations.failures, 0);
    assert_eq!(observations.last_schedule_lateness_ms, Some(17));
    assert!(observations.last_elapsed_ms.is_some());
    let before: i64 = sqlx::query_scalar(
        "SELECT expires_ms FROM taskloom_leases WHERE namespace=$1 AND family=$2 AND object_id=$3",
    )
    .bind(&key.namespace.0)
    .bind(key.family)
    .bind(&key.id)
    .fetch_one(&db.0.pool)
    .await
    .unwrap();
    let _ = lease.diagnostics().await;
    let after: i64 = sqlx::query_scalar(
        "SELECT expires_ms FROM taskloom_leases WHERE namespace=$1 AND family=$2 AND object_id=$3",
    )
    .bind(&key.namespace.0)
    .bind(key.family)
    .bind(&key.id)
    .fetch_one(&db.0.pool)
    .await
    .unwrap();
    assert_eq!(before, after, "inspection must never refresh expiry");
    drop(lease);
    db.close().await;
}

#[tokio::test]
async fn explicit_database_expiry_refuses_renewal_and_records_guard_without_guessing_its_cause() {
    let (_dir, db, key, lease) = setup().await;
    sqlx::query(
        "UPDATE taskloom_leases SET expires_ms=0 WHERE namespace=$1 AND family=$2 AND object_id=$3",
    )
    .bind(&key.namespace.0)
    .bind(key.family)
    .bind(&key.id)
    .execute(&db.0.pool)
    .await
    .unwrap();
    assert!(renew(&lease, Duration::ZERO).await.is_err());
    assert!(lease.check().await.is_err());
    let result = lease.diagnostics().await;
    assert!(matches!(
        result.database,
        LeaseDatabaseObservation::Present {
            state: LeaseObservedState::Expired,
            expires_unix_ms: 0,
            ..
        }
    ));
    assert_eq!(result.locally_known_lost, Some(true));
    let samples = result.local_renewal.unwrap();
    assert_eq!(samples.last_failure, Some(LeaseFailureClass::LeaseRefused));
    assert_eq!(samples.failures, 1);
    assert_eq!(samples.guard_refusals, 1);
    drop(lease);
    db.close().await;
}

#[tokio::test]
async fn explicit_epoch_owner_change_is_fenced_and_cold_pool_does_not_invent_local_renewals() {
    let (dir, db, key, lease) = setup().await;
    sqlx::query("UPDATE taskloom_leases SET owner='a-different-private-owner',epoch=epoch+1 WHERE namespace=$1 AND family=$2 AND object_id=$3").bind(&key.namespace.0).bind(key.family).bind(&key.id).execute(&db.0.pool).await.unwrap();
    assert!(lease.check().await.is_err());
    let result = lease.diagnostics().await;
    assert!(matches!(
        result.database,
        LeaseDatabaseObservation::Present {
            state: LeaseObservedState::Fenced,
            ..
        }
    ));
    let cold = SqlDatabase::sqlite(
        dir.path().join("private-lease-state.sqlite"),
        DatabaseOptions::default(),
    )
    .await
    .unwrap();
    let result = cold
        .objects(key.namespace.clone())
        .lease_diagnostics(&key.id)
        .await
        .unwrap();
    assert!(result.local_renewal.is_none());
    assert!(result.expected_owner_sha256.is_none());
    assert!(result.locally_known_lost.is_none());
    assert!(!serde_json::to_string(&result)
        .unwrap()
        .contains("a-different-private-owner"));
    cold.close().await;
    drop(lease);
    db.close().await;
}

#[tokio::test]
async fn pool_closed_is_explicitly_unavailable_while_local_failure_sample_remains_readable() {
    let (_dir, db, _key, lease) = setup().await;
    db.close().await;
    assert!(renew(&lease, Duration::ZERO).await.is_err());
    let diagnostics = lease.diagnostics().await;
    assert!(matches!(
        diagnostics.database,
        LeaseDatabaseObservation::Unavailable {
            failure: LeaseFailureClass::PoolClosed
        }
    ));
    assert_eq!(
        diagnostics.local_renewal.unwrap().last_failure,
        Some(LeaseFailureClass::PoolClosed)
    );
}

#[tokio::test]
async fn schema_mismatch_is_observed_without_migration_or_owner_revival() {
    let (_dir, db, _key, lease) = setup().await;
    sqlx::query("UPDATE taskloom_meta SET version=4 WHERE singleton=1")
        .execute(&db.0.pool)
        .await
        .unwrap();
    assert!(renew(&lease, Duration::ZERO).await.is_err());
    let value = lease.diagnostics().await;
    assert!(matches!(
        value.database,
        LeaseDatabaseObservation::Present {
            state: LeaseObservedState::SchemaMismatch,
            schema_version: Some(4),
            ..
        }
    ));
    assert_eq!(
        value.local_renewal.unwrap().last_failure,
        Some(LeaseFailureClass::LeaseRefused)
    );
    drop(lease);
    db.close().await;
}

#[tokio::test]
async fn blocked_diagnostic_pool_wait_does_not_retain_the_last_owner_arc() {
    use std::future::Future;
    let (_dir, db, key, lease) = setup().await;
    let mut connections = Vec::new();
    for _ in 0..db.0.options.max_connections {
        connections.push(db.0.pool.acquire().await.unwrap());
    }
    let mut pending = Box::pin(db.lease_diagnostics(&key, None));
    let first = std::future::poll_fn(|cx| std::task::Poll::Ready(pending.as_mut().poll(cx))).await;
    assert!(
        first.is_pending(),
        "all database connections are deliberately held"
    );
    assert_eq!(
        Arc::strong_count(&lease),
        1,
        "read-only diagnostics must not extend the owner's lifetime across I/O"
    );
    drop(pending);
    drop(connections);
    drop(lease);
    db.close().await;
}

#[tokio::test]
async fn owned_sqlite_write_lock_reports_busy_without_exporting_server_details() {
    let (dir, db, _key, lease) = setup().await;
    let mut connections = Vec::new();
    for _ in 0..db.0.options.max_connections {
        connections.push(db.0.pool.acquire().await.unwrap());
    }
    let mut available = connections.pop().unwrap();
    // Fault injection is confined to this disposable connection. Production
    // PRAGMA busy_timeout and lease TTL are not changed.
    sqlx::query("PRAGMA busy_timeout=0")
        .execute(&mut *available)
        .await
        .unwrap();
    let admin = AnyPool::connect(
        &SqlDatabase::sqlite_url(dir.path().join("private-lease-state.sqlite")).unwrap(),
    )
    .await
    .unwrap();
    let blocker = admin.begin_with("BEGIN IMMEDIATE").await.unwrap();
    drop(available);
    assert!(renew(&lease, Duration::ZERO).await.is_err());
    let value = lease.diagnostics().await;
    assert_eq!(
        value.local_renewal.as_ref().unwrap().last_failure,
        Some(LeaseFailureClass::BusyOrLocked)
    );
    assert!(!serde_json::to_string(&value)
        .unwrap()
        .contains("private-object"));
    blocker.rollback().await.unwrap();
    drop(connections);
    admin.close().await;
    drop(lease);
    db.close().await;
}

#[tokio::test]
#[ignore = "requires explicitly owned TASKLOOM_TEST_POSTGRES_URL; UUID namespace only, no schema reset"]
async fn postgres_real_diagnostics_metadata_scope_and_cold_pool_smoke() {
    let url = std::env::var("TASKLOOM_TEST_POSTGRES_URL")
        .expect("explicit owned PostgreSQL URL required");
    let db = SqlDatabase::connect(&url, DatabaseOptions::default())
        .await
        .unwrap();
    let namespace = DatabaseNamespace::new(
        "lease-diag-fixture",
        &uuid::Uuid::new_v4().simple().to_string(),
    )
    .unwrap();
    let objects = db.objects(namespace.clone());
    // The host has already migrated its owned database. Do not migrate,
    // truncate, drop, reset, or modify global metadata in this smoke test.
    let owner = objects.acquire("private-pg-object").await.unwrap();
    let observation = owner.diagnostics().await;
    match &observation.database {
        LeaseDatabaseObservation::Present {
            database_unix_ms,
            expires_unix_ms,
            owner_sha256,
            epoch,
            schema_version,
            state,
        } => {
            assert!(*epoch > 0);
            assert!(*expires_unix_ms > *database_unix_ms);
            assert_eq!(*schema_version, Some(DATABASE_SCHEMA_VERSION));
            assert_eq!(*state, LeaseObservedState::Active);
            assert_eq!(owner_sha256.len(), 64);
            assert_eq!(
                observation.expected_owner_sha256.as_ref(),
                Some(owner_sha256)
            );
        }
        other => panic!("expected actual PostgreSQL lease metadata, got {other:?}"),
    }
    assert!(observation.local_renewal.is_some());
    let cold = SqlDatabase::connect(&url, DatabaseOptions::default())
        .await
        .unwrap();
    let scoped = cold.objects(namespace.clone());
    let from_cold = scoped.lease_diagnostics("private-pg-object").await.unwrap();
    assert!(matches!(
        from_cold.database,
        LeaseDatabaseObservation::Present {
            state: LeaseObservedState::Active,
            ..
        }
    ));
    assert!(from_cold.local_renewal.is_none());
    assert!(from_cold.expected_owner_sha256.is_none());
    let missing = scoped
        .lease_diagnostics("missing-private-object")
        .await
        .unwrap();
    assert!(matches!(
        missing.database,
        LeaseDatabaseObservation::Missing {
            schema_version: Some(DATABASE_SCHEMA_VERSION),
            ..
        }
    ));
    let other_namespace = DatabaseNamespace::new(
        "lease-diag-fixture",
        &uuid::Uuid::new_v4().simple().to_string(),
    )
    .unwrap();
    let isolated = cold
        .objects(other_namespace)
        .lease_diagnostics("private-pg-object")
        .await
        .unwrap();
    assert!(matches!(
        isolated.database,
        LeaseDatabaseObservation::Missing { .. }
    ));
    let serialized = serde_json::to_string(&observation).unwrap();
    for secret in [&namespace.0, "private-pg-object", &url] {
        assert!(!serialized.contains(secret));
    }
    cold.close().await;
    drop(owner);
    db.close().await;
}
