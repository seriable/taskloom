#[path="common.rs"] mod common;
use rig_core::providers::openai::OpenAIConfig;
use rig_agent::{AgentBuilder, tool::{Tool, ToolContext}};
use serde_json::Value;
#[derive(Debug, thiserror::Error)] #[error("bounded benchmark tool failed")] struct ToolError;
struct Multiply;
impl Tool for Multiply {
    const NAME: &'static str = "multiply";
    type Error = ToolError; type Args = common::Args; type Output = Value;
    fn description(&self) -> String { common::DESCRIPTION.into() }
    fn parameters(&self) -> Value { common::schema() }
    async fn call(&self, _: &mut ToolContext, args: Self::Args) -> Result<Value, ToolError> {
        common::tool(args).await.map_err(|_| ToolError)
    }
}
#[tokio::main]
async fn main() {
    let model = OpenAIConfig::new(common::env("BENCH_KEY")).with_base_url(format!("{}/v1",common::env("BENCH_ORIGIN"))).client().chat(common::env("BENCH_MODEL"));
    let agent = AgentBuilder::new(model).preamble(common::SYSTEM).temperature(0.0).max_tokens(256).default_max_turns(6).tool(Multiply).build();
    match agent.prompt(common::env("BENCH_PROMPT")).await {
        Ok(reply) => common::output(&reply.output().to_string(), true),
        Err(_) => common::output("", false),
    }
}
