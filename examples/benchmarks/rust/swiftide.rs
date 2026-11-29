#[path="common.rs"] mod common;
use swiftide::{agents, chat_completion::{ChatMessage, Tool, ToolCall, ToolSpec, ToolOutput, errors::ToolError}, traits::AgentContext};
use std::sync::{Arc, Mutex};
#[derive(Clone)] struct Multiply;
#[async_trait::async_trait]
impl Tool for Multiply {
    async fn invoke(&self,_: &dyn AgentContext,call:&ToolCall)->Result<ToolOutput,ToolError> {
        let args=serde_json::from_str(call.args().unwrap_or("{}"))?;
        common::tool(args).await.map(|v|v.to_string().into()).map_err(|e| ToolError::from(anyhow::anyhow!(e.to_string())))
    }
    fn name(&self)->std::borrow::Cow<'_,str>{"multiply".into()}
    fn tool_spec(&self)->ToolSpec { ToolSpec{name:"multiply".into(),description:common::DESCRIPTION.into(),parameters_schema:Some(serde_json::from_value(common::schema()).unwrap())} }
}
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut options = swiftide::integrations::openai::Options::builder();
    options.temperature(0.0).max_completion_tokens(256).parallel_tool_calls(false);
    let llm = swiftide::integrations::openai::OpenAI::builder().api_base(format!("{}/v1",common::env("BENCH_ORIGIN"))).api_key(common::env("BENCH_KEY")).default_prompt_model(common::env("BENCH_MODEL")).default_options(options).build()?;
    let text = Arc::new(Mutex::new(String::new())); let sink=text.clone();
    let mut agent=agents::Agent::builder().llm(&llm).system_prompt(common::SYSTEM).without_default_stop_tool().tools([Multiply.boxed()]).limit(6).tool_retry_limit(0).on_new_message(move |_,message| {
        if let ChatMessage::Assistant(Some(value),_) = message { *sink.lock().unwrap()=value.clone(); }
        Box::pin(async {Ok(())})
    }).build()?;
    let completed=agent.query(common::env("BENCH_PROMPT")).await.is_ok();
    common::output(&text.lock().unwrap(),completed); Ok(())
}
