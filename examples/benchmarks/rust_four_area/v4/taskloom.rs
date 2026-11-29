#[path = "../common.rs"]
mod common;
use std::{collections::BTreeSet, sync::Arc};
use taskloom::{openai::OpenAiCompatible, runtime::*, Gateway, GatewayTransport};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let input = common::input();
    let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(common::env("FOUR_INPUT"))?)?;
    let final_schema = raw.get("final_output_schema").ok_or("missing final output contract")?.clone();
    let model = GatewayTransport::new(Arc::new(Gateway::default()),
        OpenAiCompatible::new(format!("{}/v1", common::env("FOUR_ORIGIN")), common::env("FOUR_KEY")));
    let mut tools = ToolRegistry::new();
    let mut policy = ToolPolicy::default();
    for spec in input.tools {
        policy = policy.allow(&spec.name);
        let name = spec.name.clone();
        tools.register(FnTool::new(ToolDefinition { name: spec.name, description: spec.description,
            input_schema: spec.parameters, effect: if spec.effect == "read_only" { ToolEffect::ReadOnly } else { ToolEffect::NonIdempotent },
            permissions: BTreeSet::new() }, move |args, _: ToolContext| {
                let name = name.clone();
                async move { common::call(&name, args).await.map_err(|_| ToolError("bounded evaluation tool failed".into())) }
            }))?;
    }
    let limits = RunLimits { max_steps: input.max_model_requests, max_tool_calls: input.max_tool_calls, ..Default::default() };
    let report = AgentLoop::new(&model, &tools, input.model).with_limits(limits)
        .with_policy(policy).with_temperature(0.0).with_output_tokens(input.output_tokens)
        .with_output_policy(FinalOutputPolicy::JsonSchema { schema: final_schema, max_repairs: 0 });
    if std::env::var("FOUR_NATIVE_MODE").as_deref() == Ok("durable") {
        let store = FileRunStore::new(&input.native_dir);
        let durable = DurableAgent::new(&report, &store);
        let resumed = std::env::var("FOUR_ROLE").as_deref() == Ok("resume");
        let state = if resumed { durable.resume(&input.case_id).await }
            else { durable.start(&input.case_id, vec![Message::system(input.system), Message::user(input.prompt)]).await };
        let mut state = match state {
            Ok(state) => state,
            Err(error) => {
                common::diagnostic("", false, serde_json::json!({"status":"refused", "error":error.to_string(), "profile":"FileRunStore+DurableAgent"}));
                return Ok(());
            }
        };
        loop {
            if state.status == RunStatus::WaitingApproval {
                let request = state.pending_approval().unwrap().clone();
                common::save_native("approval-receipt.json", &serde_json::to_value(&request)?);
                if !resumed && std::env::var("FOUR_FAULT").as_deref() == Ok("approval_changed_args") {
                    common::park("native_approval_pending").await;
                }
                durable.decide(&input.case_id, &request.request_id, ApprovalDecision { approved:true, actor:"frozen-case-operator".into(), note:"Exact preauthorized synthetic evaluation ticket".into() }).await?;
                state = durable.resume(&input.case_id).await?;
                continue;
            }
            if state.status == RunStatus::NeedsRecovery && std::env::var("FOUR_FAULT").as_deref() == Ok("before_tool_kill") {
                let step = state.tool_steps.iter().find(|step| matches!(step.progress, ToolProgress::Uncertain { .. })).cloned();
                if let Some(step) = step {
                    if step.definition.effect == ToolEffect::ReadOnly {
                        durable.reconcile(&input.case_id, &step.call.id, RecoveryDecision::RetrySafe { actor:"frozen-case-operator".into(), note:"Explicit recovery of the same read-only pre-dispatch operation".into() }).await?;
                        state = durable.resume(&input.case_id).await?;
                        continue;
                    }
                }
            }
            break;
        }
        common::diagnostic(state.report.final_text().unwrap_or_default(), state.status == RunStatus::Finished,
            serde_json::json!({"status":state.status,"budget":state.report.budget,"tool_steps":state.tool_steps,"profile":"FileRunStore+DurableAgent"}));
    } else {
        let report = report.run(&input.case_id, vec![Message::system(input.system), Message::user(input.prompt)]).await;
        common::diagnostic(report.final_text().unwrap_or_default(), report.stop_reason == StopReason::Completed,
            serde_json::json!({"stop_reason": report.stop_reason, "events": report.events, "budget": report.budget}));
    }
    Ok(())
}
