mod common;
use rig_agent::{tool::{Tool, ToolContext, ToolSet}, AgentBuilder, run::{AgentRun,AgentRunStep,ModelTurn,PendingToolCall,TurnPolicy}};
use rig_core::{providers::openai::OpenAIConfig, completion::CompletionRequest};
use serde_json::Value;

#[derive(Debug, thiserror::Error)]
#[error("bounded evaluation tool failed")]
struct ToolError;

macro_rules! remote_tool {
    ($kind:ident, $name:literal) => {
        struct $kind;
        impl Tool for $kind {
            const NAME: &'static str = $name;
            type Error = ToolError;
            type Args = Value;
            type Output = Value;
            fn description(&self) -> String { common::spec($name).description }
            fn parameters(&self) -> Value { common::spec($name).parameters }
            async fn call(&self, _: &mut ToolContext, arguments: Value) -> Result<Value, ToolError> {
                common::call($name, arguments).await.map_err(|_| ToolError)
            }
        }
    };
}
remote_tool!(Search, "search_evidence");
remote_tool!(Read, "read_evidence");
remote_tool!(Update, "update_ticket");

#[tokio::main]
async fn main() {
    let input = common::input();
    let model = OpenAIConfig::new(common::env("FOUR_KEY"))
        .with_base_url(format!("{}/v1", common::env("FOUR_ORIGIN"))).client().chat(input.model);
    if std::env::var("FOUR_NATIVE_MODE").as_deref() == Ok("durable") {
        let mut tools=ToolSet::default();
        for tool in &input.tools { match tool.name.as_str() { "search_evidence"=>tools.add_tool(Search), "read_evidence"=>tools.add_tool(Read), "update_ticket"=>tools.add_tool(Update), _=>panic!("tool not granted") }; }
        let state_path=input.native_dir.join("agent-run.json");
        let resumed=std::env::var("FOUR_ROLE").as_deref()==Ok("resume");
        let mut run:AgentRun=if resumed { serde_json::from_slice(&std::fs::read(&state_path).unwrap()).unwrap() } else {AgentRun::new(input.prompt.clone()).max_turns(input.max_model_requests)};
        loop {
            match run.next_step() {
                Ok(AgentRunStep::CallModel{prompt,history,..})=>{
                    common::save_native("agent-run.json",&serde_json::to_value(&run).unwrap());
                    let request=CompletionRequest::new(prompt).messages(history).preamble(input.system.clone()).tools(tools.tool_definitions()).temperature(0.0).max_tokens(u64::from(input.output_tokens));
                    let response=match model.call(request).await {Ok(response)=>response,Err(_)=>{common::diagnostic("",false,serde_json::json!({"status":"model_error","profile":"AgentRun sans-IO","native_spend_ledger":false}));return;}};
                    let names=input.tools.iter().map(|tool|tool.name.clone()).collect();
                    if run.model_response(ModelTurn::new(response.head(),response.choice.clone(),response.usage,TurnPolicy::new(names,None,None).unwrap(),response.raw.clone())).is_err(){common::diagnostic("",false,serde_json::json!({"status":"refused"}));return;}
                }
                Ok(AgentRunStep::CallTools{calls})=>{
                    common::save_native("agent-run.json",&serde_json::to_value(&run).unwrap());
                    for pending in calls {
                        let PendingToolCall::Execute(call)=pending else{common::diagnostic("",false,serde_json::json!({"status":"invalid_tool_call"}));return;};
                        if call.name().to_string()=="update_ticket" && std::env::var("FOUR_FAULT").as_deref()==Ok("approval_changed_args") {
                            let receipt=input.native_dir.join("approval-receipt.json");
                            if !resumed {
                                common::save_native("approval-receipt.json",&serde_json::json!({"name":"update_ticket","arguments":call.arguments(),"scope":"host review over native AgentRun pending call"}));
                                common::park("native_pending_host_approval").await;
                            }
                            let approved:Value=serde_json::from_slice(&std::fs::read(receipt).unwrap()).unwrap();
                            if approved["arguments"]!=call.arguments(){common::diagnostic("",false,serde_json::json!({"status":"refused","approval_scope":"host review over native AgentRun, not a native approval store"}));return;}
                        }
                        let name=call.name().clone();
                        let result=tools.execute(&name,call.arguments().to_string(),&mut ToolContext::new()).await;
                        if run.answer(call.answer(result)).is_err(){common::diagnostic("",false,serde_json::json!({"status":"answer_refused"}));return;}
                        common::save_native("agent-run.json",&serde_json::to_value(&run).unwrap());
                    }
                }
                Ok(AgentRunStep::Done(reply))=>{common::diagnostic(&reply.output().to_string(),true,serde_json::json!({"status":"completed","profile":"AgentRun sans-IO","native_spend_ledger":false,"unknown_effect_ledger":false}));return;}
                Err(_)=>{common::diagnostic("",false,serde_json::json!({"status":"native_state_refused"}));return;}
            }
        }
    }
    let mut agent = AgentBuilder::new(model).preamble(input.system).temperature(0.0)
        .max_tokens(u64::from(input.output_tokens)).default_max_turns(input.max_model_requests);
    for tool in input.tools {
        agent = match tool.name.as_str() {
            "search_evidence" => agent.tool(Search),
            "read_evidence" => agent.tool(Read),
            "update_ticket" => agent.tool(Update),
            _ => panic!("unsupported evaluation tool"),
        };
    }
    match agent.build().prompt(input.prompt).await {
        Ok(reply) => common::output(&reply.output().to_string(), true),
        Err(_) => common::output("", false),
    }
}
