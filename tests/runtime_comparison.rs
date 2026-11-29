#![cfg(feature = "runtime")]
use futures_util::future::BoxFuture;
use serde_json::json;
use taskloom::runtime::{observability::*, *};

struct ModelFixture {
    fail: bool,
}
impl Model for ModelFixture {
    fn generate<'a>(
        &'a self,
        request: &'a ModelRequest,
        budget: &'a RunBudget,
    ) -> BoxFuture<'a, Result<ModelOutput, RuntimeError>> {
        Box::pin(async move {
            let reservation = budget.reserve_before_dispatch(7).await?;
            if self.fail {
                drop(reservation);
                return Err(RuntimeError::Protocol(
                    "PRIVATE_ERROR_TOKEN_AND_ENDPOINT".into(),
                ));
            }
            reservation.settle(3);
            Ok(ModelOutput {
                model: request.model.clone(),
                turn: AssistantTurn::text("PRIVATE_ANSWER_CONTENT"),
            })
        })
    }
}
async fn state(fail: bool) -> RunState {
    let dir = tempfile::tempdir().unwrap();
    let store = FileRunStore::new(dir.path());
    let tools = ToolRegistry::new();
    let model = ModelFixture { fail };
    let agent = AgentLoop::new(&model, &tools, "PRIVATE_MODEL_NAME").with_limits(RunLimits {
        max_cost_micros: Some(50),
        ..Default::default()
    });
    DurableAgent::new(&agent, &store)
        .start(
            "PRIVATE_RUN_ID",
            vec![Message::user("PRIVATE_PROMPT_CONTENT")],
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn ordinary_failed_run_comparison_retains_unknown_cost_and_redacts_content() {
    let left = state(true).await;
    let mut right = state(false).await;
    // A different host grant is visible as a fingerprint, never as its name.
    right.config.policy = ToolPolicy::default().grant("PRIVATE_PERMISSION_NAME");
    right.validate().unwrap();
    let before = (
        serde_json::to_vec(&left).unwrap(),
        serde_json::to_vec(&right).unwrap(),
    );
    let diff = compare_runs(&left, &right).unwrap();
    assert_eq!(diff.left.stop_reason, StopReason::ProtocolError);
    assert_eq!(diff.right.stop_reason, StopReason::Completed);
    assert_eq!(diff.left.generation_cost.uncertain_micros, 7);
    assert_eq!(diff.left.generation_cost.uncertain_attempts, 1);
    assert_eq!(diff.right.generation_cost.committed_micros, 3);
    assert!(diff
        .left
        .issues
        .iter()
        .any(|issue| issue.stage == "protocol"));
    assert!(diff
        .changed_fields
        .iter()
        .any(|field| field == "permissions_sha256"));
    assert_eq!(diff.first_message_difference, Some(1));
    let output = serde_json::to_string(&diff).unwrap();
    for secret in [
        "PRIVATE_PROMPT_CONTENT",
        "PRIVATE_ANSWER_CONTENT",
        "PRIVATE_ERROR_TOKEN_AND_ENDPOINT",
        "PRIVATE_MODEL_NAME",
        "PRIVATE_RUN_ID",
        "PRIVATE_PERMISSION_NAME",
    ] {
        assert!(!output.contains(secret));
    }
    assert_eq!(
        before,
        (
            serde_json::to_vec(&left).unwrap(),
            serde_json::to_vec(&right).unwrap()
        ),
        "comparison must not refund or mutate either run"
    );
}

#[tokio::test]
async fn same_snapshot_is_empty_and_invalid_checkpoint_is_rejected_without_panicking() {
    let state = state(false).await;
    let diff = compare_runs(&state, &state).unwrap();
    assert!(diff.changed_fields.is_empty());
    assert_eq!(diff.first_message_difference, None);
    assert_eq!(diff.first_event_difference, None);
    let mut invalid = state.clone();
    invalid.initial_message_count = invalid.report.messages.len() + 1;
    assert!(compare_runs(&state, &invalid).is_err());
    invalid = state.clone();
    invalid.version += 1;
    assert!(compare_runs(&invalid, &state).is_err());
}

#[tokio::test]
async fn precise_tool_argument_difference_is_located_without_exporting_tool_content() {
    struct Calls(&'static str);
    impl Model for Calls {
        fn generate<'a>(
            &'a self,
            request: &'a ModelRequest,
            _: &'a RunBudget,
        ) -> BoxFuture<'a, Result<ModelOutput, RuntimeError>> {
            Box::pin(async move {
                Ok(ModelOutput {
                    model: request.model.clone(),
                    turn: AssistantTurn {
                        tool_calls: vec![ToolCall {
                            id: "PRIVATE_CALL".into(),
                            name: "PRIVATE_WRITE_TOOL".into(),
                            arguments: json!({"value":self.0}),
                        }],
                        ..Default::default()
                    },
                })
            })
        }
    }
    let model = Calls("PRIVATE_TOOL_ARGUMENT_A");
    let mut tools = ToolRegistry::new();
    tools
        .register(FnTool::new(
            ToolDefinition {
                name: "PRIVATE_WRITE_TOOL".into(),
                description: "PRIVATE_TOOL_DESCRIPTION".into(),
                effect: ToolEffect::NonIdempotent,
                permissions: Default::default(),
                input_schema: json!({"type":"object"}),
            },
            |_, _| async { panic!("unapproved write must not run") },
        ))
        .unwrap();
    let agent = AgentLoop::new(&model, &tools, "fixture")
        .with_policy(ToolPolicy::default().allow("PRIVATE_WRITE_TOOL"));
    let dir = tempfile::tempdir().unwrap();
    let left = DurableAgent::new(&agent, &FileRunStore::new(dir.path()))
        .start("PRIVATE_RUN", vec![Message::user("PRIVATE_INPUT")])
        .await
        .unwrap();
    assert_eq!(left.status, RunStatus::WaitingApproval);
    let other_model = Calls("PRIVATE_TOOL_ARGUMENT_B");
    let other_agent = AgentLoop::new(&other_model, &tools, "fixture").with_policy(
        ToolPolicy::default()
            .allow("PRIVATE_WRITE_TOOL")
            .grant("PRIVATE_CHANGED_SCOPE"),
    );
    let right = DurableAgent::new(&other_agent, &FileRunStore::new(dir.path()))
        .start("PRIVATE_OTHER_RUN", vec![Message::user("PRIVATE_INPUT")])
        .await
        .unwrap();
    let diff = compare_runs(&left, &right).unwrap();
    assert!(diff.left.issues.iter().any(|i| i.stage == "authorization"));
    assert!(diff
        .changed_fields
        .iter()
        .any(|f| f == "permissions_sha256"));
    assert_eq!(diff.first_tool_step_difference, Some(0));
    let output = serde_json::to_string(&diff).unwrap();
    assert!(!output.contains("PRIVATE_"));
}
