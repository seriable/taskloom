//! Opt-in, bounded local timing evidence. No prompts, outputs, paths, model
//! names, credentials, errors, or network export are retained.
use std::collections::VecDeque;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const CAPACITY: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskPhase {
    Task,
    Lookup,
    Send,
    Record,
    Decode,
    Cache,
    StoreMkdir,
    StoreBlockingQueue,
    StoreLock,
    StoreWriteSyncPersist,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PhaseStatus {
    InFlight,
    Returned,
    /// The future/guard was dropped before returning. This does not prove
    /// that a blocking write stopped, nor distinguish cancellation and panic.
    Dropped,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PhaseObservation {
    pub sequence: u64,
    pub phase: TaskPhase,
    pub status: PhaseStatus,
    pub started_ms: u64,
    pub elapsed_ms: u64,
    pub budget_ms: Option<u64>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DiagnosticSnapshot {
    pub capacity: usize,
    pub evicted: u64,
    pub schedule_samples: u64,
    pub maximum_schedule_lateness_ms: Option<u64>,
    pub phases: Vec<PhaseObservation>,
}

struct Entry {
    value: PhaseObservation,
    began: Instant,
}
struct State {
    origin: Instant,
    sequence: u64,
    entries: VecDeque<Entry>,
    evicted: u64,
    schedule_samples: u64,
    maximum_schedule_lateness_ms: Option<u64>,
}

/// Explicitly scope a run, then read `snapshot()` even after a deadline.
/// Retains at most 128 phase observations across all scopes sharing this handle.
/// `returned` means control returned, not that the operation succeeded.
#[derive(Clone)]
pub struct TaskDiagnostics(Arc<Mutex<State>>);
impl Default for TaskDiagnostics {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(State {
            origin: Instant::now(),
            sequence: 0,
            entries: VecDeque::with_capacity(CAPACITY),
            evicted: 0,
            schedule_samples: 0,
            maximum_schedule_lateness_ms: None,
        })))
    }
}
impl TaskDiagnostics {
    pub async fn scope<F: Future>(&self, work: F) -> F::Output {
        // A probe is created only for this explicitly enabled scope. Aborting
        // the enclosing future also aborts its owned probe via Drop.
        let handle = self.clone();
        let period = Duration::from_millis(20);
        let first_tick = tokio::time::Instant::now() + period;
        let probe = AbortProbe(tokio::spawn(async move {
            let mut timer = tokio::time::interval_at(first_tick, period);
            timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                let scheduled = timer.tick().await;
                let delay =
                    millis(tokio::time::Instant::now().saturating_duration_since(scheduled));
                let mut state = handle.0.lock().unwrap_or_else(|e| e.into_inner());
                state.schedule_samples = state.schedule_samples.saturating_add(1);
                state.maximum_schedule_lateness_ms =
                    Some(state.maximum_schedule_lateness_ms.unwrap_or(0).max(delay));
            }
        }));
        let result = ACTIVE.scope(self.clone(), work).await;
        drop(probe);
        result
    }
    pub fn snapshot(&self) -> DiagnosticSnapshot {
        let state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let phases = state
            .entries
            .iter()
            .map(|entry| {
                let mut value = entry.value.clone();
                if value.status == PhaseStatus::InFlight {
                    value.elapsed_ms = millis(entry.began.elapsed());
                }
                value
            })
            .collect();
        DiagnosticSnapshot {
            capacity: CAPACITY,
            evicted: state.evicted,
            schedule_samples: state.schedule_samples,
            maximum_schedule_lateness_ms: state.maximum_schedule_lateness_ms,
            phases,
        }
    }
    fn begin(&self, phase: TaskPhase) -> PhaseGuard {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        state.sequence = state.sequence.saturating_add(1);
        let sequence = state.sequence;
        let began = Instant::now();
        let started_ms = millis(state.origin.elapsed());
        if state.entries.len() == CAPACITY {
            state.entries.pop_front();
            state.evicted = state.evicted.saturating_add(1);
        }
        state.entries.push_back(Entry {
            value: PhaseObservation {
                sequence,
                phase,
                status: PhaseStatus::InFlight,
                started_ms,
                elapsed_ms: 0,
                budget_ms: None,
            },
            began,
        });
        PhaseGuard {
            observation: Some((self.clone(), sequence)),
            returned: false,
        }
    }
}
tokio::task_local! { static ACTIVE: TaskDiagnostics; }
struct AbortProbe(tokio::task::JoinHandle<()>);
impl Drop for AbortProbe {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(crate) struct PhaseGuard {
    observation: Option<(TaskDiagnostics, u64)>,
    returned: bool,
}
impl PhaseGuard {
    pub(crate) fn returned(mut self) {
        self.returned = true;
    }
    pub(crate) fn budget(&self, budget: Option<Duration>) {
        let Some((diagnostics, sequence)) = &self.observation else {
            return;
        };
        let mut state = diagnostics.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = state
            .entries
            .iter_mut()
            .find(|entry| entry.value.sequence == *sequence)
        {
            entry.value.budget_ms = budget.map(millis);
        }
    }
}
impl Drop for PhaseGuard {
    fn drop(&mut self) {
        let Some((diagnostics, sequence)) = &self.observation else {
            return;
        };
        let mut state = diagnostics.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = state
            .entries
            .iter_mut()
            .find(|entry| entry.value.sequence == *sequence)
        {
            entry.value.elapsed_ms = millis(entry.began.elapsed());
            entry.value.status = if self.returned {
                PhaseStatus::Returned
            } else {
                PhaseStatus::Dropped
            };
        }
    }
}
pub(crate) fn phase(phase: TaskPhase) -> PhaseGuard {
    ACTIVE
        .try_with(|diagnostics| diagnostics.begin(phase))
        .unwrap_or(PhaseGuard {
            observation: None,
            returned: false,
        })
}
/// Propagate only the explicit diagnostic handle into owned blocking work.
pub(crate) fn active() -> Option<TaskDiagnostics> {
    ACTIVE.try_with(Clone::clone).ok()
}
pub(crate) fn phase_on(handle: &Option<TaskDiagnostics>, phase: TaskPhase) -> PhaseGuard {
    handle
        .as_ref()
        .map(|handle| handle.begin(phase))
        .unwrap_or(PhaseGuard {
            observation: None,
            returned: false,
        })
}
fn millis(value: Duration) -> u64 {
    u64::try_from(value.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test(flavor = "current_thread")]
    async fn scheduler_delay_is_measured_without_claiming_which_resource_caused_it() {
        let diagnostics = TaskDiagnostics::default();
        diagnostics
            .scope(async {
                std::thread::sleep(Duration::from_millis(80));
                tokio::time::sleep(Duration::from_millis(30)).await;
            })
            .await;
        let observed = diagnostics.snapshot();
        assert!(observed.schedule_samples > 0);
        assert!(observed.maximum_schedule_lateness_ms.unwrap() >= 50);
    }

    #[tokio::test]
    async fn two_second_task_deadline_observes_store_lock_and_does_not_claim_blocking_write_stopped(
    ) {
        use crate::{
            Agent, Answer, Environment, FnTransport, PromptTask, Protocol, Recording, TaskError,
            TaskSpec,
        };
        let dir = tempfile::tempdir().unwrap();
        let label = "private-diagnostic-fixture";
        let folder = dir.path().join(label);
        std::fs::create_dir_all(&folder).unwrap();
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(folder.join(".taskloom-store.lock"))
            .unwrap();
        fs2::FileExt::lock_exclusive(&lock).unwrap();
        let environment =
            Environment::new().with_recording(Recording::Record(dir.path().to_path_buf()));
        let transport = FnTransport(|_: crate::transport::Request<'_>| {
            Ok(Answer::Json(serde_json::json!({"ok": true})))
        });
        let task = PromptTask::new(
            label,
            TaskSpec::new("private-model", Protocol::Json, 0.0, 100)
                .deadline(Duration::from_secs(2)),
            "private-system",
            "private-prompt",
            crate::json_value,
        );
        let diagnostics = TaskDiagnostics::default();
        let result = diagnostics
            .scope(Agent::new(&transport, &environment).run_traced(&task))
            .await;
        let observed = diagnostics.snapshot();
        eprintln!(
            "TASKLOOM_DIAGNOSTIC {}",
            serde_json::json!({"kind": "task", "branch": "store_lock_control", "snapshot": observed})
        );
        // Release the owned lock before asserting, so any assertion failure
        // cannot leave Tokio shutdown waiting for our own blocking writer.
        drop(lock);
        assert!(
            matches!(result, Err(TaskError::Deadline(limit)) if limit == Duration::from_secs(2))
        );
        assert!(observed
            .phases
            .iter()
            .any(|value| value.phase == TaskPhase::Send && value.status == PhaseStatus::Returned));
        assert!(observed
            .phases
            .iter()
            .any(|value| value.phase == TaskPhase::Record && value.status == PhaseStatus::Dropped));
        assert!(observed
            .phases
            .iter()
            .any(|value| value.phase == TaskPhase::StoreLock
                && value.status == PhaseStatus::InFlight));
        assert!(observed
            .phases
            .iter()
            .any(|value| value.phase == TaskPhase::Task && value.budget_ms == Some(2000)));
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if diagnostics.snapshot().phases.iter().any(|value| {
                    value.phase == TaskPhase::StoreWriteSyncPersist
                        && value.status == PhaseStatus::Returned
                }) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        let serialized = serde_json::to_string(&diagnostics.snapshot()).unwrap();
        for secret in [
            label,
            "private-model",
            "private-system",
            "private-prompt",
            &dir.path().display().to_string(),
        ] {
            assert!(!serialized.contains(secret));
        }
    }

    #[tokio::test]
    async fn timeout_retains_dropped_phase_and_memory_is_bounded() {
        let diagnostics = TaskDiagnostics::default();
        diagnostics
            .scope(async {
                let result = tokio::time::timeout(Duration::from_millis(10), async {
                    let _phase = phase(TaskPhase::Send);
                    std::future::pending::<()>().await;
                })
                .await;
                assert!(result.is_err());
            })
            .await;
        let observation = diagnostics.snapshot();
        assert_eq!(observation.phases.len(), 1);
        assert_eq!(observation.phases[0].status, PhaseStatus::Dropped);
        assert!(observation.phases[0].elapsed_ms >= 5);
        diagnostics
            .scope(async {
                for _ in 0..200 {
                    phase(TaskPhase::Lookup).returned();
                }
            })
            .await;
        let observation = diagnostics.snapshot();
        assert_eq!(observation.phases.len(), CAPACITY);
        assert_eq!(observation.evicted, 73);
        assert!(observation
            .phases
            .iter()
            .all(|value| value.status == PhaseStatus::Returned));
        assert!(!serde_json::to_string(&observation)
            .unwrap()
            .contains("prompt"));
    }
}
