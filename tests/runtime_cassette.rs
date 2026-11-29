#![cfg(feature = "runtime")]
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use futures_util::future::BoxFuture;
use serde_json::{json, Value};
use taskloom::runtime::replay::*;
use taskloom::runtime::*;

fn source() -> String {
    "1".repeat(64)
}
fn provider() -> String {
    "2".repeat(64)
}
fn marker(path: &Path, text: &str) {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    writeln!(file, "{text}").unwrap();
    file.sync_all().unwrap();
}
fn lines(path: &Path) -> usize {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .count()
}
struct Fixture {
    root: PathBuf,
    crash_model: bool,
}
impl Model for Fixture {
    fn generate<'a>(
        &'a self,
        request: &'a ModelRequest,
        budget: &'a RunBudget,
    ) -> BoxFuture<'a, Result<ModelOutput, RuntimeError>> {
        Box::pin(async move {
            budget.reserve_before_dispatch(0).await?.settle(0);
            marker(
                &self.root.join("model-dispatches"),
                "actual fixture model callback",
            );
            if self.crash_model {
                if std::env::var("TASKLOOM_CASSETTE_HOLD").as_deref() == Ok("1") {
                    marker(&self.root.join("held-boundary"), "model intent is durable");
                    std::future::pending::<()>().await;
                }
                std::process::exit(73);
            }
            let turn = if request
                .messages
                .iter()
                .any(|m| matches!(m, Message::Tool { .. }))
            {
                AssistantTurn::text("written from a separately approved exact call")
            } else {
                let n = if request
                    .messages
                    .iter()
                    .any(|m| matches!(m, Message::User {content} if content == "changed"))
                {
                    8
                } else {
                    7
                };
                AssistantTurn {
                    tool_calls: vec![ToolCall {
                        id: "write-1".into(),
                        name: "write".into(),
                        arguments: json!({"n":n}),
                    }],
                    provider_state: Some(ProviderContinuation {
                        protocol: "fixture-private-v1".into(),
                        provider_identity: provider(),
                        endpoint: "https://private.fixture".into(),
                        model: request.model.clone(),
                        response: json!({"opaque":"private-model-state-do-not-export"}),
                    }),
                    ..Default::default()
                }
            };
            Ok(ModelOutput {
                turn,
                model: request.model.clone(),
            })
        })
    }
}
fn definition() -> ToolDefinition {
    ToolDefinition {
        name: "write".into(),
        description: "create a fixture local effect once".into(),
        effect: ToolEffect::NonIdempotent,
        permissions: BTreeSet::from(["write".into()]),
        input_schema: json!({"type":"object","properties":{"n":{"type":"integer"}},"required":["n"],"additionalProperties":false}),
    }
}
fn tools(root: &Path, recorder: Option<&CassetteRecorder>, crash: bool) -> ToolRegistry {
    let mut registry = ToolRegistry::new();
    let root = root.to_path_buf();
    let tool = FnTool::new(definition(), move |args: Value, context: ToolContext| {
        let path = root.join(format!("effect-{}", context.run_id));
        let held = root.join("held-boundary");
        async move {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .map_err(|e| ToolError(e.to_string()))?;
            file.write_all(args.to_string().as_bytes())
                .and_then(|()| file.sync_all())
                .map_err(|e| ToolError(e.to_string()))?;
            if crash {
                if std::env::var("TASKLOOM_CASSETTE_HOLD").as_deref() == Ok("1") {
                    marker(&held, "effect already fsynced before callback return");
                    std::future::pending::<()>().await;
                }
                std::process::exit(73);
            }
            Ok(json!({"created":true,"n":args["n"]}))
        }
    });
    if let Some(recorder) = recorder {
        registry.register(recorder.tool(tool)).unwrap();
    } else {
        registry.register(tool).unwrap();
    }
    registry
}
fn agent<'a>(model: &'a dyn Model, registry: &'a ToolRegistry) -> AgentLoop<'a> {
    AgentLoop::new(model, registry, "fixture")
        .with_label("cassette-fixture-v1")
        .with_limits(RunLimits {
            max_cost_micros: Some(0),
            ..Default::default()
        })
        .with_policy(ToolPolicy::default().allow("write").grant("write"))
}
fn decision() -> ApprovalDecision {
    ApprovalDecision {
        approved: true,
        actor: "fixture-operator".into(),
        note: "reviewed exact local effect".into(),
    }
}
async fn operation(root: &Path, action: &str) {
    let store = FileRunStore::new(root.join("runs"));
    let file = root.join("cassette.json");
    if action.starts_with("replay-") {
        let snapshot = CassetteSnapshot::load(&file).unwrap();
        let replay = snapshot.replay(&source(), &provider(), "replayed").unwrap();
        let state = match action {
            "replay-start" => replay.start(&store).await.unwrap(),
            "replay-approve" => {
                let state = store.inspect("replayed").await.unwrap().unwrap();
                let original = store.inspect("original").await.unwrap().unwrap();
                let old_ticket = &original.tool_steps[0].approvals[0].request.request_id;
                assert!(replay.decide(&store, old_ticket, decision()).await.is_err());
                replay
                    .decide(
                        &store,
                        &state.pending_approval().unwrap().request_id,
                        decision(),
                    )
                    .await
                    .unwrap()
            }
            "replay-resume" => replay.resume(&store).await.unwrap(),
            _ => panic!("unknown action"),
        };
        if action == "replay-start" {
            assert_eq!(state.status, RunStatus::WaitingApproval);
            assert!(state.tool_steps[0].approvals.is_empty());
        }
        if action == "replay-resume" {
            assert_eq!(state.report.stop_reason, StopReason::Completed);
            assert_eq!(state.report.budget.committed_micros, 0);
            assert_eq!(replay.consumed_boundaries().unwrap(), 3);
        }
        return;
    }
    let fixture = Fixture {
        root: root.into(),
        crash_model: action == "record-crash-model",
    };
    let registry = tools(root, None, false);
    let raw_agent = agent(&fixture, &registry);
    let durable = DurableAgent::new(&raw_agent, &store);
    if action == "approve" {
        let state = store.inspect("original").await.unwrap().unwrap();
        durable
            .decide(
                "original",
                &state.pending_approval().unwrap().request_id,
                decision(),
            )
            .await
            .unwrap();
        return;
    }
    let state = if action == "record-start" || action == "record-crash-model" {
        durable
            .create(
                "original",
                vec![Message::system("host role"), Message::user("original")],
            )
            .await
            .unwrap()
    } else {
        store.inspect("original").await.unwrap().unwrap()
    };
    let contract = CassetteContract::for_run(source(), provider(), &state).unwrap();
    let recorder = if action == "record-start" || action == "record-crash-model" {
        CassetteRecorder::create(&file, contract).unwrap()
    } else {
        CassetteRecorder::open(&file, &contract).unwrap()
    };
    let recorded_model = recorder.model(&fixture);
    let registry = tools(root, Some(&recorder), action == "record-crash-effect");
    let recorded_agent = agent(&recorded_model, &registry);
    let state = DurableAgent::new(&recorded_agent, &store)
        .resume("original")
        .await
        .unwrap();
    if action == "record-start" {
        assert_eq!(state.status, RunStatus::WaitingApproval);
    } else {
        recorder.seal(&state).unwrap();
    }
}

#[tokio::test]
#[ignore = "internal owned process fixture"]
async fn cassette_process_worker() {
    operation(
        Path::new(&std::env::var("TASKLOOM_CASSETTE_ROOT").unwrap()),
        &std::env::var("TASKLOOM_CASSETTE_ACTION").unwrap(),
    )
    .await;
}
fn process_command(root: &Path, action: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "cassette_process_worker",
            "--ignored",
            "--nocapture",
        ])
        .env("TASKLOOM_CASSETTE_ROOT", root)
        .env("TASKLOOM_CASSETTE_ACTION", action);
    command.env_remove("TASKLOOM_CASSETTE_HOLD");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    command
}
fn process(root: &Path, action: &str) -> std::process::Output {
    process_command(root, action).output().unwrap()
}
fn child(root: &Path, action: &str) {
    let output = process(root, action);
    assert!(
        output.status.success(),
        "{action}: {} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[tokio::test]
async fn real_process_record_and_replay_require_new_approval_and_never_dispatch_live_callbacks() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for action in ["record-start", "approve", "record-resume"] {
        child(root, action);
    }
    assert_eq!(lines(&root.join("model-dispatches")), 2);
    assert!(root.join("effect-original").is_file());
    let snapshot = CassetteSnapshot::load(root.join("cassette.json")).unwrap();
    assert!(snapshot.summary().sealed);
    assert_eq!(snapshot.summary().boundaries, 3);
    assert!(!serde_json::to_string(&snapshot.summary())
        .unwrap()
        .contains("private-model-state"));
    assert!(snapshot
        .replay(&"3".repeat(64), &provider(), "different-code")
        .is_err());
    assert!(snapshot
        .replay(&source(), &"4".repeat(64), "different-account")
        .is_err());
    assert!(snapshot.replay(&source(), &provider(), "original").is_err());
    for action in [
        "replay-start",
        "replay-approve",
        "replay-resume",
        "replay-resume",
    ] {
        child(root, action);
    }
    assert_eq!(lines(&root.join("model-dispatches")), 2);
    assert!(!root.join("effect-replayed").exists());
    let store = FileRunStore::new(root.join("runs"));
    let origin = store.inspect("original").await.unwrap().unwrap();
    let replayed = store.inspect("replayed").await.unwrap().unwrap();
    assert_eq!(origin.report.messages, replayed.report.messages);
    assert_ne!(
        origin.tool_steps[0].approvals[0].request.request_id,
        replayed.tool_steps[0].approvals[0].request.request_id
    );
    assert_eq!(snapshot.compare(&snapshot).unwrap().len(), 0);
    let fixture = Fixture {
        root: root.into(),
        crash_model: false,
    };
    let registry = tools(root, None, false);
    let raw_agent = agent(&fixture, &registry);
    let durable = DurableAgent::new(&raw_agent, &store);
    let plan = snapshot
        .branch("branched", vec![Message::user("changed")], &"3".repeat(64))
        .unwrap();
    let fresh = plan.create(&durable).await.unwrap();
    assert_eq!(fresh.status, RunStatus::Ready);
    assert!(fresh.tool_steps.is_empty());
    assert_eq!(fresh.report.steps, 0);
    let recorder = CassetteRecorder::create(
        root.join("branch.json"),
        CassetteContract::for_run("3".repeat(64), provider(), &fresh).unwrap(),
    )
    .unwrap();
    let recorded = recorder.model(&fixture);
    let registry = tools(root, Some(&recorder), false);
    let branch_agent = agent(&recorded, &registry);
    let branch_durable = DurableAgent::new(&branch_agent, &store);
    let pending = branch_durable.resume("branched").await.unwrap();
    assert_eq!(pending.status, RunStatus::WaitingApproval);
    assert_eq!(
        pending.pending_approval().unwrap().call.arguments,
        json!({"n":8})
    );
    assert!(pending.tool_steps[0].approvals.is_empty());
    assert!(durable
        .decide(
            "branched",
            &origin.tool_steps[0].approvals[0].request.request_id,
            decision()
        )
        .await
        .is_err());
    assert!(!root.join("effect-branched").exists());
    branch_durable
        .decide(
            "branched",
            &pending.pending_approval().unwrap().request_id,
            decision(),
        )
        .await
        .unwrap();
    let completed = branch_durable.resume("branched").await.unwrap();
    recorder.seal(&completed).unwrap();
    let diff = snapshot.compare(&recorder.snapshot().unwrap()).unwrap();
    assert!(diff.iter().any(|d| d.field == "source"));
    assert!(diff.iter().any(|d| d.field == "initial_input"));
    assert!(diff.iter().any(|d| d.sequence.is_some()));
    let output = serde_json::to_string(&diff).unwrap();
    assert!(!output.contains("private-model-state"));
    assert!(!output.contains("changed"));
    assert!(root.join("effect-branched").is_file());
}

#[tokio::test]
async fn abrupt_exit_after_model_or_real_effect_intent_keeps_unknown_and_cannot_replay_or_record_again(
) {
    for crash in ["record-crash-model", "record-crash-effect"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        if crash == "record-crash-effect" {
            child(root, "record-start");
            child(root, "approve");
        }
        let output = process(root, crash);
        assert_eq!(output.status.code(), Some(73));
        let snapshot = CassetteSnapshot::load(root.join("cassette.json")).unwrap();
        assert_eq!(snapshot.summary().unknown_boundaries, 1);
        assert!(!snapshot.summary().sealed);
        assert!(snapshot
            .replay(&source(), &provider(), "unsafe-retry")
            .is_err());
        assert!(snapshot
            .branch("unsafe-branch", vec![Message::user("retry")], &source())
            .is_err());
        assert!(CassetteRecorder::open(root.join("cassette.json"), snapshot.contract()).is_err());
        assert_eq!(
            root.join("effect-original").exists(),
            crash == "record-crash-effect"
        );
    }
}

#[tokio::test]
async fn request_and_tool_definition_or_arguments_divergence_fail_before_any_new_dispatch() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    child(root, "record-start");
    let store = FileRunStore::new(root.join("runs"));
    let state = store.inspect("original").await.unwrap().unwrap();
    let contract = CassetteContract::for_run(source(), provider(), &state).unwrap();
    let recorder = CassetteRecorder::open(root.join("cassette.json"), &contract).unwrap();
    let forbidden = FnTool::new(definition(), forbidden_call);
    let wrapped = recorder.tool(forbidden);
    assert!(wrapped
        .execute(
            json!({"n":99}),
            ToolContext {
                run_id: "original".into(),
                call_id: "write-1".into()
            }
        )
        .await
        .is_err());
    let mut changed = definition();
    changed.description = "changed definition".into();
    let forbidden = FnTool::new(changed, forbidden_call);
    assert!(recorder
        .tool(forbidden)
        .execute(
            json!({"n":7}),
            ToolContext {
                run_id: "original".into(),
                call_id: "write-1".into()
            }
        )
        .await
        .is_err());
    assert_eq!(lines(&root.join("model-dispatches")), 1);
    assert!(!root.join("effect-original").exists());
    assert!(
        CassetteRecorder::open(root.join("cassette.json"), &contract).is_err(),
        "active recorder OS lock must exclude a second writer"
    );
    drop(recorder);
    let fixture = Fixture {
        root: root.into(),
        crash_model: false,
    };
    let registry = tools(root, None, false);
    let live = agent(&fixture, &registry);
    let fresh = DurableAgent::new(&live, &store)
        .create("input-check", vec![Message::user("exact original")])
        .await
        .unwrap();
    let contract2 = CassetteContract::for_run(source(), provider(), &fresh).unwrap();
    let recorder2 = CassetteRecorder::create(root.join("input.json"), contract2.clone()).unwrap();
    let model = recorder2.model(&fixture);
    let exact = ModelRequest {
        label: contract2.config.label.clone(),
        model: contract2.config.model.clone(),
        messages: contract2.initial_messages.clone(),
        tools: contract2.config.tools.clone(),
        temperature: contract2.config.temperature,
        max_output_tokens: contract2.config.max_output_tokens,
    };
    for field in ["messages", "model", "tools", "output"] {
        let mut changed = exact.clone();
        match field {
            "messages" => changed.messages = vec![Message::user("changed")],
            "model" => changed.model = "other-model".into(),
            "tools" => changed.tools.clear(),
            _ => changed.max_output_tokens += 1,
        }
        assert!(model
            .generate(&changed, &RunBudget::new(Some(0)))
            .await
            .is_err());
    }
    assert_eq!(recorder2.snapshot().unwrap().summary().boundaries, 0);
    assert_eq!(lines(&root.join("model-dispatches")), 1);
    let mut changed_contract = contract.clone();
    changed_contract.config.policy.grants.clear();
    assert!(CassetteRecorder::open(root.join("cassette.json"), &changed_contract).is_err());
    let mut file: Value =
        serde_json::from_slice(&std::fs::read(root.join("cassette.json")).unwrap()).unwrap();
    file["data"]["version"] = json!(999);
    std::fs::write(
        root.join("tampered.json"),
        serde_json::to_vec(&file).unwrap(),
    )
    .unwrap();
    assert!(CassetteSnapshot::load(root.join("tampered.json")).is_err());
}

async fn forbidden_call(_: Value, _: ToolContext) -> Result<Value, ToolError> {
    panic!("divergence must never reach a real callback")
}

struct UnknownUsage;
impl Model for UnknownUsage {
    fn generate<'a>(
        &'a self,
        request: &'a ModelRequest,
        budget: &'a RunBudget,
    ) -> BoxFuture<'a, Result<ModelOutput, RuntimeError>> {
        Box::pin(async move {
            let _unknown = budget.reserve_before_dispatch(7).await?;
            Ok(ModelOutput {
                turn: AssistantTurn::text("returned text with unknown final usage"),
                model: request.model.clone(),
            })
        })
    }
}
#[tokio::test]
async fn unknown_model_bill_is_inspectable_but_cannot_be_sealed_or_replayed() {
    let dir = tempfile::tempdir().unwrap();
    let store = FileRunStore::new(dir.path().join("runs"));
    let tools = ToolRegistry::new();
    let limits = RunLimits {
        max_cost_micros: Some(100),
        ..Default::default()
    };
    let raw = AgentLoop::new(&UnknownUsage, &tools, "fixture").with_limits(limits.clone());
    let created = DurableAgent::new(&raw, &store)
        .create("unknown", vec![Message::user("question")])
        .await
        .unwrap();
    let recorder = CassetteRecorder::create(
        dir.path().join("unknown.json"),
        CassetteContract::for_run(source(), provider(), &created).unwrap(),
    )
    .unwrap();
    let model = recorder.model(&UnknownUsage);
    let agent = AgentLoop::new(&model, &tools, "fixture").with_limits(limits);
    let state = DurableAgent::new(&agent, &store)
        .resume("unknown")
        .await
        .unwrap();
    assert_eq!(state.report.budget.uncertain_micros, 7);
    assert!(recorder.seal(&state).is_err());
    assert_eq!(recorder.snapshot().unwrap().summary().unknown_boundaries, 1);
    drop(recorder);
    let snapshot = CassetteSnapshot::load(dir.path().join("unknown.json")).unwrap();
    assert!(snapshot
        .replay(&source(), &provider(), "replay-unknown")
        .is_err());
}

struct OwnedChild(std::process::Child);
impl Drop for OwnedChild {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}
#[tokio::test]
async fn actual_owned_os_kill_keeps_model_and_effect_intents_unknown_without_reissue() {
    for crash in ["record-crash-model", "record-crash-effect"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        if crash == "record-crash-effect" {
            child(root, "record-start");
            child(root, "approve");
        }
        let mut command = process_command(root, crash);
        command
            .env("TASKLOOM_CASSETTE_HOLD", "1")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let mut owned = OwnedChild(command.spawn().unwrap());
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !root.join("held-boundary").exists() {
                assert!(owned.0.try_wait().unwrap().is_none());
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        owned.0.kill().unwrap();
        owned.0.wait().unwrap();
        let snapshot = CassetteSnapshot::load(root.join("cassette.json")).unwrap();
        assert_eq!(snapshot.summary().unknown_boundaries, 1);
        assert!(snapshot
            .replay(&source(), &provider(), "after-kill")
            .is_err());
        assert!(CassetteRecorder::open(root.join("cassette.json"), snapshot.contract()).is_err());
        assert_eq!(
            root.join("effect-original").exists(),
            crash == "record-crash-effect"
        );
        assert!(!root.join("effect-after-kill").exists());
    }
}
