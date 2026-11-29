//! Test instrumentation copied into immutable historical/current snapshots by
//! historical_schema_drill.py. No external model or external effect is invoked.
use futures_util::future::BoxFuture;
use serde_json::{json, Value};
use sqlx::Row;
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use taskloom::runtime::{database::*, *};

fn scope() -> DatabaseNamespace {
    DatabaseNamespace::new("historical-tenant", "historical-project").unwrap()
}
struct FixtureModel {
    approval: bool,
}
impl Model for FixtureModel {
    fn generate<'a>(
        &'a self,
        request: &'a ModelRequest,
        budget: &'a RunBudget,
    ) -> BoxFuture<'a, Result<ModelOutput, RuntimeError>> {
        Box::pin(async move {
            budget.reserve_before_dispatch(7).await?.settle(3);
            let mut turn = AssistantTurn::text("historical fixture response");
            if self.approval {
                turn.tool_calls.push(ToolCall {
                    id: "historical-call".into(),
                    name: "fixture_effect".into(),
                    arguments: json!({"value":7}),
                });
            }
            Ok(ModelOutput {
                model: request.model.clone(),
                turn,
            })
        })
    }
}
fn registry(calls: Arc<AtomicUsize>) -> ToolRegistry {
    let mut tools = ToolRegistry::new();
    tools.register(FnTool::new(ToolDefinition {
        name: "fixture_effect".into(), description: "never invoked migration fixture".into(),
        effect: ToolEffect::NonIdempotent, permissions: Default::default(),
        input_schema: json!({"type":"object","properties":{"value":{"type":"integer"}},"required":["value"],"additionalProperties":false}),
    }, move |_, _| { let calls=calls.clone(); async move { calls.fetch_add(1,Ordering::SeqCst); Ok(Value::Null) } })).unwrap();
    tools
}
fn blocking_registry(calls: Arc<AtomicUsize>, entered: Arc<tokio::sync::Notify>) -> ToolRegistry {
    let mut tools = ToolRegistry::new();
    let definition = registry(Arc::new(AtomicUsize::new(0)))
        .definitions(&ToolPolicy::default().allow("fixture_effect"))[0]
        .clone();
    tools
        .register(FnTool::new(definition, move |_, _| {
            let calls = calls.clone();
            let entered = entered.clone();
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                entered.notify_one();
                futures_util::future::pending::<Result<Value, ToolError>>().await
            }
        }))
        .unwrap();
    tools
}
fn token_file() -> std::path::PathBuf {
    std::env::var("TASKLOOM_MIGRATION_TOKEN_FILE")
        .unwrap()
        .into()
}
async fn create_interrupted_effect(db: &SqlDatabase) -> RunState {
    let calls = Arc::new(AtomicUsize::new(0));
    let entered = Arc::new(tokio::sync::Notify::new());
    let tools = blocking_registry(calls.clone(), entered.clone());
    let model = FixtureModel { approval: true };
    let agent = AgentLoop::new(&model, &tools, "historical-fixture")
        .with_policy(ToolPolicy::default().allow("fixture_effect"))
        .with_limits(RunLimits {
            max_cost_micros: Some(100),
            ..Default::default()
        });
    let runs = db.runs(scope());
    let durable = DurableAgent::new(&agent, &runs);
    let pending = durable
        .start(
            "post-backup-unknown-effect",
            vec![Message::user(
                "approved fixture effect interrupted after dispatch",
            )],
        )
        .await
        .unwrap();
    let request = pending.pending_approval().unwrap();
    durable
        .decide(
            "post-backup-unknown-effect",
            &request.request_id,
            ApprovalDecision {
                approved: true,
                actor: "fixture-reviewer".into(),
                note: "approve local blocked fixture only".into(),
            },
        )
        .await
        .unwrap();
    let mut executing = Box::pin(durable.resume("post-backup-unknown-effect"));
    tokio::select! {
        _=entered.notified() => {},
        result=&mut executing => panic!("fixture unexpectedly finished: {}",result.is_ok()),
    }
    drop(executing);
    let cancelled = durable
        .cancel(
            "post-backup-unknown-effect",
            "fixture-reviewer",
            "preserve interrupted unknown effect",
        )
        .await
        .unwrap();
    assert!(matches!(
        cancelled.tool_steps[0].progress,
        ToolProgress::Uncertain { .. }
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    cancelled
}
fn unknown() -> BudgetSnapshot {
    BudgetSnapshot {
        generation: 1,
        limit_micros: Some(100),
        committed_micros: 11,
        in_flight_micros: 13,
        in_flight_attempts: 1,
        uncertain_micros: 7,
        uncertain_attempts: 1,
        ..Default::default()
    }
}

// BEGIN_QUOTA_API
async fn quota(db: &SqlDatabase, initialize: bool) -> Value {
    let store = db.generation_quota(scope());
    let mut state = store.snapshot().await.unwrap();
    if initialize && state.usage.is_none() {
        state = store
            .configure(
                Some(GenerationQuota {
                    currency: "USD".into(),
                    max_cost_micros: 100,
                    max_outstanding_attempts: 4,
                }),
                0,
                "migration-fixture-operator",
                "import original historical spending without resetting unknown",
            )
            .await
            .unwrap();
    }
    serde_json::to_value(state).unwrap()
}
// END_QUOTA_API

async fn inspect(db: &SqlDatabase) -> Value {
    let runs = db.runs(scope());
    let sessions = db.sessions(scope());
    let pending = sessions.load("approval-session").await.unwrap().unwrap();
    let run_id = pending
        .active
        .as_ref()
        .map(|b| &b.run_id)
        .or_else(|| pending.turns.last().map(|t| &t.binding.run_id))
        .unwrap();
    let approval = runs.inspect(run_id).await.unwrap().unwrap();
    approval.validate().unwrap();
    let complete = sessions.load("completed-session").await.unwrap().unwrap();
    complete.validate().unwrap();
    let budget = runs
        .inspect_budget("legacy-unknown")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(budget, unknown());
    json!({"dataset":db.identity().await.unwrap(),"approval_session":pending,"approval_run":approval,"completed_session":complete,"legacy_unknown":budget,"quota":quota(db,false).await,"identities":db.identities().snapshot().await.unwrap(),"unknown_effect":runs.inspect("post-backup-unknown-effect").await.unwrap()})
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let url = std::env::var("TASKLOOM_MIGRATION_URL").unwrap();
    let db = SqlDatabase::connect(&url, DatabaseOptions::default())
        .await
        .unwrap();
    let action = args.get(1).unwrap().as_str();
    let mut checks = json!({});
    match action {
        "seed" => {
            db.migrate().await.unwrap();
            let identities = db.identities();
            identities
                .put_user(
                    ServiceUser {
                        id: "historical-approver".into(),
                        enabled: true,
                        memberships: vec![ProjectMembership {
                            tenant: "historical-tenant".into(),
                            project: "historical-project".into(),
                            role: ProjectRole::Approver,
                        }],
                    },
                    0,
                    "migration-fixture-operator",
                )
                .await
                .unwrap();
            let issued = identities
                .issue_token(
                    "historical-approver",
                    Duration::from_secs(3600),
                    "migration-fixture-operator",
                )
                .await
                .unwrap();
            std::fs::write(token_file(), issued.bearer.as_str()).unwrap();
            let calls = Arc::new(AtomicUsize::new(0));
            let tools = registry(calls.clone());
            let model = FixtureModel { approval: true };
            let agent = AgentLoop::new(&model, &tools, "historical-fixture")
                .with_policy(ToolPolicy::default().allow("fixture_effect"))
                .with_limits(RunLimits {
                    max_cost_micros: Some(100),
                    ..Default::default()
                });
            let runs = db.runs(scope());
            let sessions = db.sessions(scope());
            let manager = SessionManager::new(&sessions);
            manager
                .create(
                    "approval-session",
                    vec!["historical system instruction".into()],
                )
                .await
                .unwrap();
            let durable = DurableAgent::new(&agent, &runs);
            let turn = manager
                .run_turn(
                    &durable,
                    "approval-session",
                    "approval-turn",
                    "request a reviewed effect",
                )
                .await
                .unwrap();
            assert_eq!(turn.run.status, RunStatus::WaitingApproval);
            assert!(turn.run.pending_approval().is_some());
            assert!(turn.session.active.is_some());
            let text = FixtureModel { approval: false };
            let empty = ToolRegistry::new();
            let text_agent =
                AgentLoop::new(&text, &empty, "historical-fixture").with_limits(RunLimits {
                    max_cost_micros: Some(100),
                    ..Default::default()
                });
            let text_durable = DurableAgent::new(&text_agent, &runs);
            manager
                .create("completed-session", vec!["historical transcript".into()])
                .await
                .unwrap();
            let completed = manager
                .run_turn(
                    &text_durable,
                    "completed-session",
                    "completed-turn",
                    "original completed input",
                )
                .await
                .unwrap();
            assert_eq!(completed.run.report.stop_reason, StopReason::Completed);
            assert_eq!(completed.session.turns.len(), 1);
            let lease = runs.acquire("legacy-unknown").await.unwrap();
            lease.save_budget(&unknown()).await.unwrap();
            drop(lease);
            checks["initialized_quota"] = quota(&db, true).await;
            checks["tool_invocations"] = json!(calls.load(Ordering::SeqCst));
            assert_eq!(calls.load(Ordering::SeqCst), 0);
            checks["state"] = inspect(&db).await;
        }
        "cold" => {
            checks["state"] = inspect(&db).await;
        }
        "refuse-new" => {
            assert!(db.identity().await.is_err());
            assert!(db.runs(scope()).inspect("anything").await.is_err());
            assert!(db
                .runs(scope())
                .acquire("old-writer-must-refuse")
                .await
                .is_err());
            assert!(db.sessions(scope()).load("approval-session").await.is_err());
            assert!(db.migrate().await.is_err());
            checks = json!({"identity_refused":true,"read_refused":true,"writer_refused":true,"session_refused":true,"migrate_refused":true});
        }
        "migrate-current" => {
            assert!(db.identity().await.is_err());
            assert!(db.runs(scope()).acquire("not-migrated").await.is_err());
            assert!(db.sessions(scope()).load("approval-session").await.is_err());
            db.migrate().await.unwrap();
            checks["state"] = inspect(&db).await;
            checks["explicit_migration_only"] = json!(true);
        }
        "mutate-current" => {
            checks["quota_before"] = quota(&db, true).await;
            let identities = db.identities();
            let bearer = std::fs::read_to_string(token_file()).unwrap();
            let cached = identities.authenticate(&bearer).await.unwrap();
            identities
                .authorize(&cached, &scope(), ProjectPermission::Approve)
                .await
                .unwrap();
            let catalog = identities.snapshot().await.unwrap();
            let token = catalog.tokens.values().next().unwrap();
            identities
                .revoke_token(&token.id, "migration-fixture-operator")
                .await
                .unwrap();
            let mut disabled = catalog.users["historical-approver"].clone();
            disabled.enabled = false;
            identities
                .put_user(disabled, catalog.revision + 1, "migration-fixture-operator")
                .await
                .unwrap();
            assert!(identities.authenticate(&bearer).await.is_err());
            assert!(identities
                .authorize(&cached, &scope(), ProjectPermission::Approve)
                .await
                .is_err());
            let calls = Arc::new(AtomicUsize::new(0));
            let tools = registry(calls.clone());
            let model = FixtureModel { approval: true };
            let agent = AgentLoop::new(&model, &tools, "historical-fixture")
                .with_policy(ToolPolicy::default().allow("fixture_effect"))
                .with_limits(RunLimits {
                    max_cost_micros: Some(100),
                    ..Default::default()
                });
            let runs = db.runs(scope());
            let sessions = db.sessions(scope());
            let manager = SessionManager::new(&sessions);
            let session = manager.load("approval-session").await.unwrap();
            let run_id = &session.active.as_ref().unwrap().run_id;
            let durable = DurableAgent::new(&agent, &runs);
            let original = runs.inspect(run_id).await.unwrap().unwrap();
            assert!(durable
                .decide(
                    run_id,
                    "changed-approval-id",
                    ApprovalDecision {
                        approved: false,
                        actor: "fixture-reviewer".into(),
                        note: "wrong ticket".into()
                    }
                )
                .await
                .is_err());
            let request = original.pending_approval().unwrap();
            let decided = durable
                .decide(
                    run_id,
                    &request.request_id,
                    ApprovalDecision {
                        approved: false,
                        actor: "fixture-reviewer".into(),
                        note: "migration fixture rejection".into(),
                    },
                )
                .await
                .unwrap();
            assert_eq!(decided.report.stop_reason, StopReason::PermissionDenied);
            assert_eq!(decided.tool_steps[0].approvals[0].request, *request);
            manager
                .abandon_turn(
                    "approval-session",
                    "approval-turn",
                    &decided,
                    "fixture-reviewer",
                    "closed after explicit rejection",
                )
                .await
                .unwrap();
            let text = FixtureModel { approval: false };
            let empty = ToolRegistry::new();
            let text_agent =
                AgentLoop::new(&text, &empty, "historical-fixture").with_limits(RunLimits {
                    max_cost_micros: Some(100),
                    ..Default::default()
                });
            let text_durable = DurableAgent::new(&text_agent, &runs);
            let completed = manager
                .run_turn(
                    &text_durable,
                    "completed-session",
                    "post-backup-turn",
                    "new input after upgrade",
                )
                .await
                .unwrap();
            assert_eq!(completed.session.turns.len(), 2);
            let snapshot = BudgetSnapshot {
                generation: 1,
                limit_micros: Some(100),
                committed_micros: 19,
                uncertain_micros: 19,
                uncertain_attempts: 1,
                ..Default::default()
            };
            let lease = runs.acquire("post-backup-unknown").await.unwrap();
            lease.save_budget(&snapshot).await.unwrap();
            drop(lease);
            checks["interrupted_effect"] =
                serde_json::to_value(create_interrupted_effect(&db).await).unwrap();
            checks["interrupted_local_fixture_invocations"] = json!(1);
            assert_eq!(calls.load(Ordering::SeqCst), 0);
            checks["state"] = inspect(&db).await;
            checks["tool_invocations"] = json!(0);
            checks["post_backup_unknown"] = serde_json::to_value(snapshot).unwrap();
        }
        "import-critical-before-admission" => {
            let ledger: Value = serde_json::from_slice(
                &std::fs::read(std::env::var("TASKLOOM_MIGRATION_LEDGER").unwrap()).unwrap(),
            )
            .unwrap();
            assert_eq!(
                db.identity().await.unwrap(),
                ledger["dataset"].as_str().unwrap()
            );
            // Revoke old grants before restoring runnable state. Only historical
            // APIs are used; unknown identity operations keep admission closed.
            let identities = db.identities();
            let bearer = std::fs::read_to_string(token_file()).unwrap();
            let cached = identities.authenticate(&bearer).await.unwrap();
            let latest: IdentitySnapshot =
                serde_json::from_value(ledger["identities"].clone()).unwrap();
            let before = identities.snapshot().await.unwrap();
            assert!(latest.events.starts_with(&before.events));
            for event in latest.events.iter().skip(before.events.len()) {
                match event.action.as_str() {
                    "revoke_token" => identities
                        .revoke_token(&event.subject, &event.actor)
                        .await
                        .unwrap(),
                    "put_user" => {
                        let revision = identities.snapshot().await.unwrap().revision;
                        identities
                            .put_user(latest.users[&event.subject].clone(), revision, &event.actor)
                            .await
                            .unwrap();
                    }
                    _ => panic!(
                        "unsupported identity replay: admission_closed/manual_review_required"
                    ),
                }
            }
            assert_eq!(identities.snapshot().await.unwrap(), latest);
            assert!(identities.authenticate(&bearer).await.is_err());
            assert!(identities
                .authorize(&cached, &scope(), ProjectPermission::Approve)
                .await
                .is_err());
            for entry in ledger["budgets"].as_array().unwrap() {
                let runs = db.runs(scope());
                let snapshot: BudgetSnapshot =
                    serde_json::from_value(entry["value"].clone()).unwrap();
                let lease = runs.acquire(entry["id"].as_str().unwrap()).await.unwrap();
                lease.save_budget(&snapshot).await.unwrap();
                assert_eq!(lease.load_budget().await.unwrap(), Some(snapshot));
                drop(lease);
            }
            let runs = db.runs(scope());
            for value in ledger["runs"].as_array().unwrap() {
                let state: RunState = serde_json::from_value(value.clone()).unwrap();
                let lease = runs.acquire(&state.report.run_id).await.unwrap();
                lease.save(&state).await.unwrap();
                assert_eq!(
                    serde_json::to_value(lease.load().await.unwrap().unwrap()).unwrap(),
                    *value
                );
                drop(lease);
            }
            let sessions = db.sessions(scope());
            let manager = SessionManager::new(&sessions);
            for value in ledger["sessions"].as_array().unwrap() {
                let latest: Session = serde_json::from_value(value.clone()).unwrap();
                let mut current = manager.load(&latest.id).await.unwrap();
                while current.turns.len() < latest.turns.len() {
                    let next = &latest.turns[current.turns.len()];
                    manager
                        .begin_turn(&latest.id, &next.binding.turn_id, &next.binding.input)
                        .await
                        .unwrap();
                    let state = runs.inspect(&next.binding.run_id).await.unwrap().unwrap();
                    current = if next.outcome == StopReason::Completed {
                        manager
                            .commit_turn(&latest.id, &next.binding.turn_id, &state)
                            .await
                            .unwrap()
                    } else {
                        manager
                            .abandon_turn(
                                &latest.id,
                                &next.binding.turn_id,
                                &state,
                                next.actor.as_deref().unwrap(),
                                next.note.as_deref().unwrap(),
                            )
                            .await
                            .unwrap()
                    };
                }
                assert_eq!(
                    serde_json::to_value(sessions.load(&latest.id).await.unwrap().unwrap())
                        .unwrap(),
                    *value
                );
            }
            checks["state"] = inspect(&db).await;
            checks["critical_imported_before_admission"] = json!(true);
            checks["revoked_token_and_cached_actor_refused"] = json!(true);
        }
        "verify-critical-gates" => {
            let calls = Arc::new(AtomicUsize::new(0));
            let tools = registry(calls.clone());
            let model = FixtureModel { approval: true };
            let agent = AgentLoop::new(&model, &tools, "historical-fixture")
                .with_policy(ToolPolicy::default().allow("fixture_effect"))
                .with_limits(RunLimits {
                    max_cost_micros: Some(100),
                    ..Default::default()
                });
            let runs = db.runs(scope());
            let durable = DurableAgent::new(&agent, &runs);
            let sessions = db.sessions(scope());
            let session = sessions.load("approval-session").await.unwrap().unwrap();
            let id = &session.turns[0].binding.run_id;
            let denied = runs.inspect(id).await.unwrap().unwrap();
            let original_ticket = &denied.tool_steps[0].approvals[0].request.request_id;
            assert!(durable
                .decide(
                    id,
                    original_ticket,
                    ApprovalDecision {
                        approved: true,
                        actor: "fixture-reviewer".into(),
                        note: "must never revive rejected ticket".into()
                    }
                )
                .await
                .is_err());
            let unknown = runs
                .inspect("post-backup-unknown-effect")
                .await
                .unwrap()
                .unwrap();
            assert!(matches!(
                unknown.tool_steps[0].progress,
                ToolProgress::Uncertain { .. }
            ));
            let resumed = durable.resume("post-backup-unknown-effect").await.unwrap();
            assert!(matches!(
                resumed.tool_steps[0].progress,
                ToolProgress::Uncertain { .. }
            ));
            assert!(durable
                .reconcile(
                    "post-backup-unknown-effect",
                    "historical-call",
                    RecoveryDecision::RetrySafe {
                        actor: "fixture-reviewer".into(),
                        note: "must refuse non-idempotent replay".into()
                    }
                )
                .await
                .is_err());
            assert_eq!(calls.load(Ordering::SeqCst), 0);
            assert!(db
                .identities()
                .authenticate(&std::fs::read_to_string(token_file()).unwrap())
                .await
                .is_err());
            checks["state"] = inspect(&db).await;
            checks["old_pending_ticket_refused"] = json!(true);
            checks["unknown_effect_preserved_no_automatic_replay"] = json!(true);
            checks["non_idempotent_retry_refused"] = json!(true);
            checks["revoked_token_refused"] = json!(true);
            checks["tool_invocations"] = json!(0);
        }
        _ => panic!("unknown acceptance action"),
    }
    db.close().await;
    // Independent raw witness: old original DDL and envelope bytes, no rewrite.
    sqlx::any::install_default_drivers();
    let pool = sqlx::AnyPool::connect(&url).await.unwrap();
    let schema: i64 = sqlx::query_scalar("SELECT version FROM taskloom_meta WHERE singleton=1")
        .fetch_one(&pool)
        .await
        .unwrap();
    let rows = sqlx::query("SELECT namespace,family,object_id,revision,body FROM taskloom_records ORDER BY namespace,family,object_id").fetch_all(&pool).await.unwrap();
    let records: Vec<Value> = rows.iter().map(|row| json!({"namespace":row.get::<String,_>("namespace"),"family":row.get::<String,_>("family"),"id":row.get::<String,_>("object_id"),"revision":row.get::<i64,_>("revision"),"body":row.get::<String,_>("body")})).collect();
    let table_sql = if url.starts_with("sqlite:") {
        "SELECT name FROM sqlite_master WHERE type='table' AND name LIKE 'taskloom_%' ORDER BY name"
    } else {
        "SELECT table_name::text AS name FROM information_schema.tables WHERE table_schema='public' AND table_name LIKE 'taskloom_%' ORDER BY table_name"
    };
    let tables: Vec<String> = sqlx::query_scalar(table_sql)
        .fetch_all(&pool)
        .await
        .unwrap();
    let now = if url.starts_with("sqlite:") {
        "CAST((julianday('now')-2440587.5)*86400000 AS BIGINT)"
    } else {
        "CAST(floor(EXTRACT(EPOCH FROM clock_timestamp())*1000) AS BIGINT)"
    };
    let live: i64 = sqlx::query_scalar(&format!(
        "SELECT count(*) FROM taskloom_leases WHERE expires_ms>{now}"
    ))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        live, 0,
        "all writers must be quiescent for backup/upgrade/rollback"
    );
    pool.close().await;
    let receipt = json!({"action":action,"schema":schema,"live_leases":live,"tables":tables,"checks":checks,"records":records});
    let output = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(args.get(2).unwrap())
        .unwrap();
    serde_json::to_writer_pretty(output, &receipt).unwrap();
    println!("acceptance action {action}: passed; schema={schema}; live_leases={live}");
}
