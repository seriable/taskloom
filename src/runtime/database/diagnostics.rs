//! Privacy-safe lease observations. Reading this module never renews a lease,
//! clears a fence, changes a timeout or authorizes dispatch.
use super::*;
use std::collections::BTreeMap;
use std::sync::Weak;
use std::time::Instant;

const MAX_LOCAL_PROBES: usize = 4096;
const MAX_RENEWAL_SAMPLES: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RenewalStep {
    PoolAcquire,
    SqlExecute,
    Returned,
    Dropped,
}

#[derive(Debug, Clone, Serialize)]
pub struct RenewalSample {
    pub attempt: u64,
    pub schedule_lateness_ms: u64,
    pub elapsed_ms: Option<u64>,
    pub pool_wait_ms: Option<u64>,
    pub sql_execute_ms: Option<u64>,
    pub step: RenewalStep,
    pub failure: Option<LeaseFailureClass>,
    pub interrupted_step: Option<RenewalStep>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaseFailureClass {
    /// Conditional UPDATE refused. This alone cannot distinguish expiry,
    /// ownership/epoch replacement, or a schema fence.
    LeaseRefused,
    PoolClosed,
    PoolTimeout,
    BusyOrLocked,
    StatementTimeoutOrCancelled,
    TransportOrProtocol,
    Database,
    Decode,
}
impl LeaseFailureClass {
    pub(super) fn sql(error: &sqlx::Error) -> Self {
        match error {
            sqlx::Error::PoolClosed => Self::PoolClosed,
            sqlx::Error::PoolTimedOut => Self::PoolTimeout,
            sqlx::Error::Io(_) | sqlx::Error::Tls(_) | sqlx::Error::Protocol(_) => {
                Self::TransportOrProtocol
            }
            sqlx::Error::Decode(_)
            | sqlx::Error::ColumnDecode { .. }
            | sqlx::Error::ColumnNotFound(_) => Self::Decode,
            sqlx::Error::Database(error) => match error.code().as_deref() {
                Some("5" | "6" | "261" | "262" | "517" | "55P03") => Self::BusyOrLocked,
                Some("57014") => Self::StatementTimeoutOrCancelled,
                _ => Self::Database,
            },
            _ => Self::Database,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct LeaseRenewalObservation {
    /// Delay from scheduling the heartbeat task until that task first runs.
    /// This is distinct from timer lateness measured after timer construction.
    pub heartbeat_spawn_delay_ms: Option<u64>,
    pub attempts: u64,
    pub successes: u64,
    pub failures: u64,
    pub in_flight: bool,
    pub last_elapsed_ms: Option<u64>,
    pub maximum_elapsed_ms: u64,
    pub last_schedule_lateness_ms: Option<u64>,
    pub maximum_schedule_lateness_ms: u64,
    /// Most recently observed failure, not a claim about the current owner.
    pub last_failure: Option<LeaseFailureClass>,
    pub guard_refusals: u64,
    pub dropped_attempts: u64,
    pub evicted_samples: u64,
    pub recent: Vec<RenewalSample>,
}
#[derive(Default)]
pub(super) struct Observations(Mutex<LeaseRenewalObservation>);
impl Observations {
    pub(super) fn task_started(&self, delay: Duration) {
        let mut value = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if value.heartbeat_spawn_delay_ms.is_none() {
            value.heartbeat_spawn_delay_ms = Some(millis(delay));
        }
    }
    pub(super) fn begin(&self, lateness: Duration) {
        let mut value = self.0.lock().unwrap_or_else(|e| e.into_inner());
        value.attempts = value.attempts.saturating_add(1);
        value.in_flight = true;
        let delay = millis(lateness);
        value.last_schedule_lateness_ms = Some(delay);
        value.maximum_schedule_lateness_ms = value.maximum_schedule_lateness_ms.max(delay);
        let attempt = value.attempts;
        if value.recent.len() == MAX_RENEWAL_SAMPLES {
            value.recent.remove(0);
            value.evicted_samples = value.evicted_samples.saturating_add(1);
        }
        value.recent.push(RenewalSample {
            attempt,
            schedule_lateness_ms: delay,
            elapsed_ms: None,
            pool_wait_ms: None,
            sql_execute_ms: None,
            step: RenewalStep::PoolAcquire,
            failure: None,
            interrupted_step: None,
        });
    }
    fn pool_acquired(&self, elapsed: Duration) {
        let mut value = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(sample) = value.recent.last_mut() {
            sample.pool_wait_ms = Some(millis(elapsed));
            sample.step = RenewalStep::SqlExecute;
        }
    }
    fn dropped(&self, elapsed: Duration) {
        let mut value = self.0.lock().unwrap_or_else(|e| e.into_inner());
        value.in_flight = false;
        value.dropped_attempts = value.dropped_attempts.saturating_add(1);
        if let Some(sample) = value.recent.last_mut() {
            sample.elapsed_ms = Some(millis(elapsed));
            sample.interrupted_step = Some(sample.step);
            sample.step = RenewalStep::Dropped;
        }
    }
    pub(super) fn finish(&self, elapsed: Duration, failure: Option<LeaseFailureClass>) {
        let mut value = self.0.lock().unwrap_or_else(|e| e.into_inner());
        value.in_flight = false;
        let elapsed = millis(elapsed);
        value.last_elapsed_ms = Some(elapsed);
        value.maximum_elapsed_ms = value.maximum_elapsed_ms.max(elapsed);
        if let Some(sample) = value.recent.last_mut() {
            sample.elapsed_ms = Some(elapsed);
            if let Some(pool_wait) = sample.pool_wait_ms {
                sample.sql_execute_ms = Some(elapsed.saturating_sub(pool_wait));
            } else {
                sample.pool_wait_ms = Some(elapsed);
            }
            sample.failure = failure;
            sample.step = RenewalStep::Returned;
        }
        if let Some(failure) = failure {
            value.failures = value.failures.saturating_add(1);
            value.last_failure = Some(failure);
        } else {
            value.successes = value.successes.saturating_add(1);
        }
    }
    pub(super) fn refused(&self) {
        let mut value = self.0.lock().unwrap_or_else(|e| e.into_inner());
        value.guard_refusals = value.guard_refusals.saturating_add(1);
    }
    pub(super) fn snapshot(&self) -> LeaseRenewalObservation {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}
fn millis(value: Duration) -> u64 {
    u64::try_from(value.as_millis()).unwrap_or(u64::MAX)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaseObservedState {
    Active,
    Expired,
    Fenced,
    SchemaMismatch,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "observation", rename_all = "snake_case")]
pub enum LeaseDatabaseObservation {
    Present {
        database_unix_ms: i64,
        expires_unix_ms: i64,
        owner_sha256: String,
        epoch: i64,
        schema_version: Option<i64>,
        state: LeaseObservedState,
    },
    Missing {
        database_unix_ms: i64,
        schema_version: Option<i64>,
    },
    Unavailable {
        failure: LeaseFailureClass,
    },
}
#[derive(Debug, Clone, Serialize)]
pub struct SqlLeaseDiagnostics {
    pub version: u32,
    pub object_sha256: String,
    pub expected_owner_sha256: Option<String>,
    pub expected_epoch: Option<i64>,
    pub locally_known_lost: Option<bool>,
    pub database: LeaseDatabaseObservation,
    /// None means this process/pool has no retained observer for that lease.
    /// It does not mean the remote/current owner has no heartbeat.
    pub local_renewal: Option<LeaseRenewalObservation>,
}

type RetainedProbe = (Weak<Lease>, Arc<Observations>);
#[derive(Default)]
pub(super) struct Registry(Mutex<BTreeMap<String, RetainedProbe>>);
impl Registry {
    pub(super) fn insert(&self, lease: &Arc<Lease>) {
        let Ok(mut entries) = self.0.lock() else {
            return;
        };
        if entries.len() >= MAX_LOCAL_PROBES {
            entries.retain(|_, (owner, _)| owner.strong_count() != 0);
        }
        let key = key_hash(&lease.key);
        if entries.len() < MAX_LOCAL_PROBES || entries.contains_key(&key) {
            entries.insert(
                key,
                (Arc::downgrade(lease), Arc::clone(&lease.observations)),
            );
        }
    }
    fn get(&self, key: &RecordKey) -> Option<Arc<Lease>> {
        self.0.lock().ok()?.get(&key_hash(key))?.0.upgrade()
    }
    fn observations(&self, key: &RecordKey) -> Option<Arc<Observations>> {
        Some(Arc::clone(&self.0.lock().ok()?.get(&key_hash(key))?.1))
    }
}
fn hash(parts: &[&str]) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    hex::encode(hash.finalize())
}
fn key_hash(key: &RecordKey) -> String {
    hash(&[
        "taskloom-lease-diagnostic-v1",
        &key.namespace.0,
        key.family,
        &key.id,
    ])
}
fn owner_hash(key: &RecordKey, owner: &str) -> String {
    hash(&["taskloom-lease-owner-v1", &key_hash(key), owner])
}

struct LocalOwner {
    owner: String,
    epoch: i64,
    known_lost: bool,
    observations: Arc<Observations>,
}
impl LocalOwner {
    fn capture(lease: &Lease) -> Self {
        Self {
            owner: lease.owner.clone(),
            epoch: lease.epoch,
            known_lost: lease.lost.load(Ordering::SeqCst),
            observations: Arc::clone(&lease.observations),
        }
    }
}

impl SqlDatabase {
    pub(super) async fn lease_diagnostics(
        &self,
        key: &RecordKey,
        held: Option<&Lease>,
    ) -> SqlLeaseDiagnostics {
        // Do not retain an owner Arc across diagnostic I/O. A last owner drop
        // must still enqueue its release even if this query is blocked.
        let expected = held.map(LocalOwner::capture).or_else(|| {
            self.0
                .diagnostics
                .get(key)
                .map(|owner| LocalOwner::capture(&owner))
        });
        let query=format!("SELECT l.owner,l.epoch,l.expires_ms,n.database_now,m.version FROM (SELECT {} AS database_now) n LEFT JOIN taskloom_meta m ON m.singleton=1 LEFT JOIN taskloom_leases l ON l.namespace=$1 AND l.family=$2 AND l.object_id=$3",self.0.backend.now());
        let database = match sqlx::query(&query)
            .bind(&key.namespace.0)
            .bind(key.family)
            .bind(&key.id)
            .fetch_one(&self.0.pool)
            .await
        {
            Err(error) => LeaseDatabaseObservation::Unavailable {
                failure: LeaseFailureClass::sql(&error),
            },
            Ok(row) => match decode(&row, key, expected.as_ref()) {
                Ok(value) => value,
                Err(_) => LeaseDatabaseObservation::Unavailable {
                    failure: LeaseFailureClass::Decode,
                },
            },
        };
        SqlLeaseDiagnostics {
            version: 1,
            object_sha256: key_hash(key),
            expected_owner_sha256: expected.as_ref().map(|v| owner_hash(key, &v.owner)),
            expected_epoch: expected.as_ref().map(|v| v.epoch),
            locally_known_lost: expected.as_ref().map(|v| v.known_lost),
            database,
            local_renewal: expected
                .as_ref()
                .map(|v| v.observations.snapshot())
                .or_else(|| {
                    self.0
                        .diagnostics
                        .observations(key)
                        .map(|value| value.snapshot())
                }),
        }
    }
}
fn decode(
    row: &AnyRow,
    key: &RecordKey,
    expected: Option<&LocalOwner>,
) -> Result<LeaseDatabaseObservation, sqlx::Error> {
    let now: i64 = row.try_get("database_now")?;
    let version: Option<i64> = row.try_get("version")?;
    let owner: Option<String> = row.try_get("owner")?;
    let Some(owner) = owner else {
        return Ok(LeaseDatabaseObservation::Missing {
            database_unix_ms: now,
            schema_version: version,
        });
    };
    let epoch: i64 = row.try_get("epoch")?;
    let expires: i64 = row.try_get("expires_ms")?;
    if epoch < 1 || owner.is_empty() {
        return Err(sqlx::Error::Protocol(
            "invalid lease diagnostic metadata".into(),
        ));
    }
    let state = if version != Some(DATABASE_SCHEMA_VERSION) {
        LeaseObservedState::SchemaMismatch
    } else if expected.is_some_and(|v| v.owner != owner || v.epoch != epoch) {
        LeaseObservedState::Fenced
    } else if expires <= now {
        LeaseObservedState::Expired
    } else {
        LeaseObservedState::Active
    };
    Ok(LeaseDatabaseObservation::Present {
        database_unix_ms: now,
        expires_unix_ms: expires,
        owner_sha256: owner_hash(key, &owner),
        epoch,
        schema_version: version,
        state,
    })
}

impl SqlRunStore {
    /// Read-only, scoped observations. Not a dispatch grant or ownership check.
    /// Private stores retain their existing access verification.
    pub async fn lease_diagnostics(&self, id: &str) -> Result<SqlLeaseDiagnostics, RuntimeError> {
        self.verify_private().await?;
        Ok(self
            .db
            .lease_diagnostics(&RecordKey::new(self.namespace.clone(), "run", id)?, None)
            .await)
    }
}
impl SqlWorkflowStore {
    /// Read-only metadata and local renewal samples when this pool retains them.
    pub async fn lease_diagnostics(&self, id: &str) -> Result<SqlLeaseDiagnostics, RuntimeError> {
        Ok(self
            .db
            .lease_diagnostics(
                &RecordKey::new(self.namespace.clone(), "workflow", id)?,
                None,
            )
            .await)
    }
}
impl SqlSessionStore {
    /// Read-only scoped session lease evidence, not a dispatch authorization.
    pub async fn lease_diagnostics(&self, id: &str) -> Result<SqlLeaseDiagnostics, RuntimeError> {
        Ok(self
            .db
            .lease_diagnostics(
                &RecordKey::new(self.namespace.clone(), "session", id)?,
                None,
            )
            .await)
    }
}
impl Lease {
    pub(super) async fn diagnostics(&self) -> SqlLeaseDiagnostics {
        self.db.lease_diagnostics(&self.key, Some(self)).await
    }
}

/// Instrument the existing renewal without retaining the owner Arc across I/O.
pub(super) async fn renew(
    db: SqlDatabase,
    key: RecordKey,
    owner: String,
    epoch: i64,
    observations: Arc<Observations>,
    lateness: Duration,
) -> Result<(), RuntimeError> {
    observations.begin(lateness);
    let began = Instant::now();
    let mut guard = RenewalGuard {
        observations: Arc::clone(&observations),
        began,
        finished: false,
    };
    let mut connection = match db.0.pool.acquire().await {
        Ok(connection) => connection,
        Err(error) => {
            observations.finish(began.elapsed(), Some(LeaseFailureClass::sql(&error)));
            guard.finished = true;
            return Err(database_error(error));
        }
    };
    observations.pool_acquired(began.elapsed());
    let result = sqlx::query(&renewal_query(&db))
        .bind(&key.namespace.0)
        .bind(key.family)
        .bind(&key.id)
        .bind(&owner)
        .bind(epoch)
        .bind(db.0.options.lease_duration.as_millis() as i64)
        .execute(&mut *connection)
        .await;
    let outcome = match result {
        Ok(value) if value.rows_affected() == 1 => Ok(()),
        Ok(_) => {
            observations.finish(began.elapsed(), Some(LeaseFailureClass::LeaseRefused));
            guard.finished = true;
            return Err(conflict("database lease renewal refused"));
        }
        Err(error) => {
            observations.finish(began.elapsed(), Some(LeaseFailureClass::sql(&error)));
            guard.finished = true;
            return Err(database_error(error));
        }
    };
    observations.finish(began.elapsed(), None);
    guard.finished = true;
    outcome
}

struct RenewalGuard {
    observations: Arc<Observations>,
    began: Instant,
    finished: bool,
}
impl Drop for RenewalGuard {
    fn drop(&mut self) {
        if !self.finished {
            self.observations.dropped(self.began.elapsed());
        }
    }
}

#[cfg(test)]
mod tests;
