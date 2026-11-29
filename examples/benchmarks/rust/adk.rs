#[path="common.rs"] mod common;
use std::{collections::HashMap,sync::Arc};
use adk_agent::LlmAgentBuilder;
use adk_core::{Content,Part,SessionId,UserId,GenerateContentConfig,Tool,ToolContext,RunConfig,StreamingMode};
use adk_model::openai::{OpenAIClient,OpenAIConfig};
use adk_session::{CreateRequest,InMemorySessionService,SessionService};
use futures_util::StreamExt;
struct Multiply;
#[async_trait::async_trait]
impl Tool for Multiply {
    fn name(&self)->&str{"multiply"}
    fn description(&self)->&str{common::DESCRIPTION}
    fn parameters_schema(&self)->Option<serde_json::Value>{Some(common::schema())}
    fn is_read_only(&self)->bool{true}
    async fn execute(&self,_:Arc<dyn ToolContext>,args:serde_json::Value)->adk_core::Result<serde_json::Value> {
        let args=serde_json::from_value(args).map_err(|_|adk_core::AdkError::tool("invalid benchmark arguments"))?;
        common::tool(args).await.map_err(|_|adk_core::AdkError::tool("bounded benchmark tool failed"))
    }
}
fn main() -> anyhow::Result<()> {
    // ADK's nested async tool-dispatch future needs more than the Windows
    // executable's default stack. Keep this adapter setting in its source hash.
    std::thread::Builder::new().stack_size(16*1024*1024).spawn(|| {
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_stack_size(16*1024*1024).enable_all().build()?.block_on(run())
    })?.join().expect("benchmark runtime thread panicked")
}
async fn run() -> anyhow::Result<()> {
    let model=OpenAIClient::new(OpenAIConfig::compatible(common::env("BENCH_KEY"),format!("{}/v1",common::env("BENCH_ORIGIN")),common::env("BENCH_MODEL")))?;
    let agent=LlmAgentBuilder::new("benchmark").instruction(common::SYSTEM).model(Arc::new(model)).tool(Arc::new(Multiply)).max_iterations(6).generate_content_config(GenerateContentConfig{temperature:Some(0.0),max_output_tokens:Some(256),..Default::default()}).build()?;
    let sessions=Arc::new(InMemorySessionService::new());
    sessions.create(CreateRequest{app_name:"benchmark".into(),user_id:"user".into(),session_id:Some("case".into()),state:HashMap::new()}).await?;
    let runner=adk_runner::Runner::builder().app_name("benchmark").agent(Arc::new(agent)).session_service(sessions as Arc<dyn SessionService>).run_config(RunConfig::builder().streaming_mode(StreamingMode::None).build()).build()?;
    let mut stream=runner.run_with_config(UserId::new("user")?,SessionId::new("case")?,Content::new("user").with_text(common::env("BENCH_PROMPT")),None).await?;
    let mut text=String::new();let mut completed=true;
    while let Some(item)=stream.next().await {
        match item {Ok(event)=> { if let Some(content)=event.llm_response.content { for part in content.parts {if let Part::Text{text:value,..}=part {text=value;}}} },Err(_)=>{completed=false;break;} }
    }
    common::output(&text,completed);Ok(())
}
