#[path="common.rs"] mod common;
use std::{collections::BTreeSet,sync::Arc};
use taskloom::{Gateway,GatewayTransport,openai::OpenAiCompatible,runtime::*};
#[tokio::main]
async fn main() -> Result<(),Box<dyn std::error::Error>> {
    let model=GatewayTransport::new(Arc::new(Gateway::default()),OpenAiCompatible::new(format!("{}/v1",common::env("BENCH_ORIGIN")),common::env("BENCH_KEY")));
    let mut tools=ToolRegistry::new();
    tools.register(FnTool::new(ToolDefinition{name:"multiply".into(),description:common::DESCRIPTION.into(),input_schema:common::schema(),effect:ToolEffect::ReadOnly,permissions:BTreeSet::new()},|args:serde_json::Value,_:ToolContext|async move{
        let args=serde_json::from_value(args).map_err(|_|ToolError("invalid benchmark arguments".into()))?;
        common::tool(args).await.map_err(|_|ToolError("bounded benchmark tool failed".into()))
    }))?;
    let mut limits=RunLimits::default(); limits.max_steps=6; limits.max_tool_calls=4;
    let report=AgentLoop::new(&model,&tools,common::env("BENCH_MODEL")).with_limits(limits).with_output_tokens(256).with_temperature(0.0).with_policy(ToolPolicy::default().allow("multiply")).run("benchmark",vec![Message::system(common::SYSTEM),Message::user(common::env("BENCH_PROMPT"))]).await;
    common::output(report.final_text().unwrap_or_default(),report.stop_reason==StopReason::Completed);Ok(())
}
