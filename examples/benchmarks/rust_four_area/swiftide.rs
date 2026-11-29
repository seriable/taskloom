mod common;
use std::sync::{Arc, Mutex};
use swiftide::{agents, chat_completion::{errors::ToolError, ChatMessage, Tool, ToolCall, ToolOutput, ToolSpec}, traits::AgentContext};

#[derive(Clone)]
struct Remote(common::ToolSpec);
#[async_trait::async_trait]
impl Tool for Remote {
    async fn invoke(&self, _: &dyn AgentContext, call: &ToolCall) -> Result<ToolOutput, ToolError> {
        let args = serde_json::from_str(call.args().unwrap_or("{}"))?;
        common::call(&self.0.name, args).await.map(|v| v.to_string().into())
            .map_err(|error| ToolError::unknown(anyhow::anyhow!(error.to_string())))
    }
    fn name(&self) -> std::borrow::Cow<'_, str> { self.0.name.as_str().into() }
    fn tool_spec(&self) -> ToolSpec {
        ToolSpec { name: self.0.name.clone(), description: self.0.description.clone(),
            parameters_schema: Some(serde_json::from_value(self.0.parameters.clone()).unwrap()) }
    }
}
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let input = common::input();
    let durable=std::env::var("FOUR_NATIVE_MODE").as_deref()==Ok("durable");
    let resumed=std::env::var("FOUR_ROLE").as_deref()==Ok("resume");
    let mut options = swiftide::integrations::openai::Options::builder();
    options.temperature(0.0).max_completion_tokens(input.output_tokens).parallel_tool_calls(false);
    let llm = swiftide::integrations::openai::OpenAI::builder()
        .api_base(format!("{}/v1", common::env("FOUR_ORIGIN"))).api_key(common::env("FOUR_KEY"))
        .default_prompt_model(input.model).default_options(options).build()?;
    let text = Arc::new(Mutex::new(String::new()));
    let sink = text.clone();
    let tools: Vec<Box<dyn Tool>> = input.tools.into_iter().map(|spec| {
        if durable && spec.name=="update_ticket" { Box::new(agents::tools::control::ApprovalRequired::new(Remote(spec))) as Box<dyn Tool> } else {Remote(spec).boxed()}
    }).collect();
    let mut builder=agents::Agent::builder();
    builder.llm(&llm).without_default_stop_tool().tools(tools).limit(input.max_model_requests).tool_retry_limit(0);
    if durable && resumed {
        let history:Vec<ChatMessage>=serde_json::from_slice(&std::fs::read(input.native_dir.join("swiftide-history.json"))?)?;
        let mut context=agents::DefaultContext::default();context.with_existing_messages(history).await?;
        if input.native_dir.join("approval-receipt.json").exists() {
            let call:ToolCall=serde_json::from_slice(&std::fs::read(input.native_dir.join("approval-receipt.json"))?)?;
            context.with_tool_feedback(std::collections::HashMap::from([(call,swiftide::traits::ToolFeedback::approved())]));
        }
        builder.context(context).no_system_prompt();
    } else {builder.system_prompt(input.system);}
    if durable {
        builder.before_tool(|agent,_| {Box::pin(async move {
            common::save_native("swiftide-history.json",&serde_json::to_value(agent.history().await?)?);Ok(())
        })});
    }
    let mut agent=builder
        .on_new_message(move |_, message| {
            if let ChatMessage::Assistant(Some(value), _) = message { *sink.lock().unwrap() = value.clone(); }
            Box::pin(async { Ok(()) })
        }).build()?;
    let mut outcome=if resumed && durable {agent.run().await} else {agent.query(input.prompt).await};
    if durable {
        loop {
            let Some(agents::StopReason::FeedbackRequired{tool_call,..})=agent.stop_reason() else {break};
            if outcome.is_err(){break;}
            let call=tool_call.clone();
            // On fault resume only the original exact ToolFeedback is supplied
            // above. A fresh pending call must remain pending, never be granted
            // a second blanket approval by the evaluation operator.
            if resumed && std::env::var("FOUR_FAULT").as_deref()==Ok("approval_changed_args") {break;}
            common::save_native("swiftide-history.json",&serde_json::to_value(agent.history().await?)?);
            common::save_native("approval-receipt.json",&serde_json::to_value(&call)?);
            if !resumed && std::env::var("FOUR_FAULT").as_deref()==Ok("approval_changed_args") {common::park("native_approval_pending").await;}
            agent.context().feedback_received(&call,&swiftide::traits::ToolFeedback::approved()).await?;
            outcome=agent.run().await;
        }
        common::save_native("swiftide-history.json",&serde_json::to_value(agent.history().await?)?);
        common::diagnostic(&text.lock().unwrap(),outcome.is_ok(),serde_json::json!({"status":if outcome.is_ok(){"completed"}else{"refused"},"profile":"DefaultContext+ApprovalRequired","native_action_ledger":false,"native_spend_ledger":false}));
    } else {common::output(&text.lock().unwrap(), outcome.is_ok());}
    Ok(())
}
