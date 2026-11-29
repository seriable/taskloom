//! Private fixture evidence only. Does not tune leases, retry or dispatch work.
use futures_util::FutureExt;
use serde::Serialize;
use serde_json::json;
use std::{
    collections::VecDeque,
    future::Future,
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use taskloom::runtime::{
    database::{SqlLeaseDiagnostics, SqlObjectStore},
    RuntimeError,
};

const CAPACITY: usize = 32;
const QUERY_LIMIT: Duration = Duration::from_millis(100);

#[derive(Clone, Serialize)]
struct Clock {
    monotonic_elapsed_ms: u64,
    wall_unix_ms: Option<i64>,
    schedule_lateness_ms: Option<u64>,
}
#[derive(Clone, Serialize)]
struct Step {
    sequence: u64,
    phase: &'static str,
    started_ms: u64,
    elapsed_ms: u64,
    outcome: &'static str,
}
struct Entry {
    step: Step,
    began: Instant,
}
#[derive(Default)]
struct History {
    sequence: u64,
    steps: VecDeque<Entry>,
    evicted_steps: u64,
    clocks: VecDeque<Clock>,
    evicted_clocks: u64,
    schedule_samples: u64,
    maximum_schedule_lateness_ms: Option<u64>,
}
struct Inner {
    origin: Instant,
    history: Mutex<History>,
    server: Mutex<Option<[Arc<std::sync::atomic::AtomicUsize>; 3]>>,
}

#[derive(Serialize)]
struct DatabaseRead {
    query_status: &'static str,
    before: Clock,
    after: Clock,
    snapshot: Option<SqlLeaseDiagnostics>,
}

#[derive(Clone)]
pub struct FailureProbe {
    inner: Arc<Inner>,
    objects: SqlObjectStore,
    object_key: String,
    branch: &'static str,
    mode: &'static str,
    secondary: Arc<Mutex<Option<SqlObjectStore>>>,
}
impl FailureProbe {
    pub fn new(
        objects: SqlObjectStore,
        object_key: String,
        branch: &'static str,
        mode: &'static str,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                origin: Instant::now(),
                history: Mutex::new(History::default()),
                server: Mutex::new(None),
            }),
            objects,
            object_key,
            branch,
            mode,
            secondary: Arc::new(Mutex::new(None)),
        }
    }
    pub fn secondary_pool(&self, objects: SqlObjectStore) {
        *self.secondary.lock().unwrap_or_else(|e| e.into_inner()) = Some(objects);
    }
    pub fn server_counters(
        &self,
        posts: Arc<std::sync::atomic::AtomicUsize>,
        gets: Arc<std::sync::atomic::AtomicUsize>,
        initializations: Arc<std::sync::atomic::AtomicUsize>,
    ) {
        *self.inner.server.lock().unwrap_or_else(|e| e.into_inner()) =
            Some([posts, gets, initializations]);
    }
    fn clock(&self, lateness: Option<u64>) -> Clock {
        Clock {
            monotonic_elapsed_ms: millis(self.inner.origin.elapsed()),
            wall_unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .and_then(|d| i64::try_from(d.as_millis()).ok()),
            schedule_lateness_ms: lateness,
        }
    }
    fn tick(&self, lateness: Option<u64>) {
        let clock = self.clock(lateness);
        let mut history = self.inner.history.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(lateness) = lateness {
            history.schedule_samples = history.schedule_samples.saturating_add(1);
            history.maximum_schedule_lateness_ms = Some(
                history
                    .maximum_schedule_lateness_ms
                    .unwrap_or(0)
                    .max(lateness),
            );
        }
        if history.clocks.len() == CAPACITY {
            history.clocks.pop_front();
            history.evicted_clocks = history.evicted_clocks.saturating_add(1);
        }
        history.clocks.push_back(clock);
    }
    async fn database_read(&self, id: &str) -> DatabaseRead {
        self.database_read_from(&self.objects, id).await
    }
    async fn database_read_from(&self, objects: &SqlObjectStore, id: &str) -> DatabaseRead {
        let before = self.clock(None);
        let result = tokio::time::timeout(QUERY_LIMIT, objects.lease_diagnostics(id)).await;
        let after = self.clock(None);
        let (query_status, snapshot) = match result {
            Ok(Ok(value)) => ("returned", Some(value)),
            Ok(Err(_)) => ("error", None),
            Err(_) => ("timeout", None),
        };
        DatabaseRead {
            query_status,
            before,
            after,
            snapshot,
        }
    }
    /// The original panic and assertions are preserved. Only private fixtures
    /// catch it temporarily so the failed owner's retained samples can be read.
    pub async fn run<T>(&self, work: impl Future<Output = T>) -> T {
        self.tick(None);
        let copied = self.clone();
        let first_tick = tokio::time::Instant::now() + Duration::from_millis(20);
        let sampler = AbortSampler(tokio::spawn(async move {
            let mut timer = tokio::time::interval_at(first_tick, Duration::from_millis(20));
            timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                let scheduled = timer.tick().await;
                copied.tick(Some(millis(
                    tokio::time::Instant::now().saturating_duration_since(scheduled),
                )));
            }
        }));
        // Before any owner is acquired: one bounded read supplies DB time,
        // bracketed by monotonic and wall observations. It never renews.
        let baseline = self.database_read(&self.object_key).await;
        let result = AssertUnwindSafe(work).catch_unwind().await;
        drop(sampler);
        match result {
            Ok(value) => value,
            Err(panic) => {
                self.report(baseline).await;
                std::panic::resume_unwind(panic)
            }
        }
    }
    async fn report(&self, baseline: DatabaseRead) {
        // Both queries start after the sampler is aborted. Diagnostic delay is
        // not misreported as the failed operation's scheduler lateness.
        let secondary = self
            .secondary
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let (session, registry, secondary) = tokio::join!(
            self.database_read(&self.object_key),
            self.database_read("mcp-persistent-registry-v1"),
            async {
                match secondary.as_ref() {
                    Some(objects) => Some(self.database_read_from(objects, &self.object_key).await),
                    None => None,
                }
            }
        );
        let (steps, clocks, evicted_steps, evicted_clocks, schedule_samples, maximum) = {
            let history = self.inner.history.lock().unwrap_or_else(|e| e.into_inner());
            let steps = history
                .steps
                .iter()
                .map(|entry| {
                    let mut step = entry.step.clone();
                    if step.outcome == "in_flight" {
                        step.elapsed_ms = millis(entry.began.elapsed());
                    }
                    step
                })
                .collect::<Vec<_>>();
            (
                steps,
                history.clocks.iter().cloned().collect::<Vec<_>>(),
                history.evicted_steps,
                history.evicted_clocks,
                history.schedule_samples,
                history.maximum_schedule_lateness_ms,
            )
        };
        let server = self.inner.server.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|counters| {
            json!({"posts":counters[0].load(std::sync::atomic::Ordering::SeqCst),"gets":counters[1].load(std::sync::atomic::Ordering::SeqCst),"initializations":counters[2].load(std::sync::atomic::Ordering::SeqCst)})
        });
        eprintln!(
            "TASKLOOM_DIAGNOSTIC {}",
            json!({"kind":"mcp_fixture", "branch":self.branch, "mode":self.mode, "snapshot": {
                "capacity":CAPACITY,"lease_duration_ms":700,"query_limit_ms":100,"evicted_steps":evicted_steps,"evicted_clocks":evicted_clocks,
            "schedule_samples":schedule_samples,"maximum_schedule_lateness_ms":maximum,"steps":steps,"clock_samples":clocks,"baseline":baseline,"session":session,"registry":registry,"secondary":secondary,"server":server
            }})
        );
    }
    pub fn enter(&self, phase: &'static str) -> StepGuard {
        let mut history = self.inner.history.lock().unwrap_or_else(|e| e.into_inner());
        history.sequence = history.sequence.saturating_add(1);
        let sequence = history.sequence;
        if history.steps.len() == CAPACITY {
            history.steps.pop_front();
            history.evicted_steps = history.evicted_steps.saturating_add(1);
        }
        history.steps.push_back(Entry {
            step: Step {
                sequence,
                phase,
                started_ms: millis(self.inner.origin.elapsed()),
                elapsed_ms: 0,
                outcome: "in_flight",
            },
            began: Instant::now(),
        });
        StepGuard {
            probe: self.clone(),
            sequence,
            outcome: "dropped",
        }
    }
    pub async fn result<T>(
        &self,
        phase: &'static str,
        work: impl Future<Output = Result<T, RuntimeError>>,
    ) -> Result<T, RuntimeError> {
        let mut step = self.enter(phase);
        let result = work.await;
        step.outcome = match &result {
            Ok(_) => "ok",
            Err(RuntimeError::Model(_)) => "model",
            Err(RuntimeError::Budget(_)) => "budget",
            Err(RuntimeError::Protocol(_)) => "protocol",
            Err(RuntimeError::Configuration(_)) => "configuration",
            Err(RuntimeError::Tool(_)) => "tool",
            Err(RuntimeError::Permission(_)) => "permission",
            Err(RuntimeError::Storage(_)) => "storage",
            Err(RuntimeError::Conflict(_)) => "conflict",
            Err(RuntimeError::Context(_)) => "context",
            Err(RuntimeError::StorageLimit(_)) => "storage_limit",
        };
        result
    }
    pub async fn wait<T>(&self, phase: &'static str, work: impl Future<Output = T>) -> T {
        let mut step = self.enter(phase);
        let result = work.await;
        step.outcome = "returned";
        result
    }
    pub fn sync<T>(&self, phase: &'static str, work: impl FnOnce() -> T) -> T {
        let mut step = self.enter(phase);
        let result = work();
        step.outcome = "returned";
        result
    }
}
pub struct StepGuard {
    probe: FailureProbe,
    sequence: u64,
    outcome: &'static str,
}
impl Drop for StepGuard {
    fn drop(&mut self) {
        let mut history = self
            .probe
            .inner
            .history
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = history
            .steps
            .iter_mut()
            .find(|entry| entry.step.sequence == self.sequence)
        {
            entry.step.elapsed_ms = millis(entry.began.elapsed());
            entry.step.outcome = self.outcome;
        }
    }
}
struct AbortSampler(tokio::task::JoinHandle<()>);
impl Drop for AbortSampler {
    fn drop(&mut self) {
        self.0.abort();
    }
}
fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

#[tokio::test(flavor = "current_thread")]
async fn controlled_runtime_block_keeps_original_panic_and_bounded_clock_evidence() {
    use taskloom::runtime::database::{DatabaseNamespace, DatabaseOptions, SqlDatabase};
    let dir = tempfile::tempdir().unwrap();
    let db = SqlDatabase::sqlite(
        dir.path().join("private-probe.sqlite"),
        DatabaseOptions {
            lease_duration: Duration::from_millis(700),
            ..DatabaseOptions::default()
        },
    )
    .await
    .unwrap();
    db.migrate().await.unwrap();
    let objects = db
        .objects(DatabaseNamespace::new("private-probe-tenant", "private-probe-project").unwrap());
    let probe = FailureProbe::new(
        objects.clone(),
        "private-probe-object".into(),
        "mcp_probe_control",
        "runtime_block",
    );
    let entered = std::sync::atomic::AtomicBool::new(false);
    let result = AssertUnwindSafe(probe.run(async {
        // Explicit ring-capacity injection, not measurements of real encodes.
        for _ in 0..64 {
            probe.sync("fixture_encode", || ());
        }
        let owner = objects.acquire("private-probe-object").await.unwrap();
        owner
            .save(&json!({"token":"private-token-sentinel"}))
            .await
            .unwrap();
        entered.store(true, std::sync::atomic::Ordering::SeqCst);
        // Explicitly hold this fixture's sole runtime thread beyond the real,
        // unchanged 700ms TTL. The expired owner must remain fail-closed.
        std::thread::sleep(Duration::from_millis(850));
        let checked = probe
            .result("verify_ownership", owner.verify_ownership())
            .await;
        assert!(checked.is_ok(), "fixture-injected-runtime-block");
    }))
    .catch_unwind()
    .await;
    assert!(entered.load(std::sync::atomic::Ordering::SeqCst));
    assert!(result.is_err(), "run must preserve the original panic");
    {
        let history = probe.inner.history.lock().unwrap();
        assert_eq!(history.steps.len(), CAPACITY);
        assert!(history.evicted_steps >= 33);
        assert!(history.clocks.len() <= CAPACITY);
        assert!(history.maximum_schedule_lateness_ms.unwrap() >= 600);
        assert!(history
            .steps
            .iter()
            .any(|entry| entry.step.outcome == "conflict"));
    }
    db.close().await;
}
