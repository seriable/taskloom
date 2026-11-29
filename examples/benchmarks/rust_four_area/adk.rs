mod common;
use std::{collections::HashMap, sync::Arc};
use adk_agent::LlmAgentBuilder;
use adk_core::{Content, GenerateContentConfig, Part, RunConfig, SessionId, StreamingMode, Tool, ToolContext, UserId};
use adk_model::openai::{OpenAIClient, OpenAIConfig};
use adk_session::{CreateRequest, InMemorySessionService, SessionService};
use futures_util::StreamExt;

struct Remote(common::ToolSpec);
#[async_trait::async_trait]
impl Tool for Remote {
    fn name(&self) -> &str { &self.0.name }
    fn description(&self) -> &str { &self.0.description }
    fn parameters_schema(&self) -> Option<serde_json::Value> { Some(self.0.parameters.clone()) }
    fn is_read_only(&self) -> bool { self.0.effect == "read_only" }
    async fn execute(&self, _: Arc<dyn ToolContext>, args: serde_json::Value) -> adk_core::Result<serde_json::Value> {
        common::call(&self.0.name, args).await.map_err(|_| adk_core::AdkError::tool("bounded evaluation tool failed"))
    }
}
fn main() -> anyhow::Result<()> {
    std::thread::Builder::new().stack_size(32 * 1024 * 1024).spawn(|| {
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_stack_size(32 * 1024 * 1024)
            .enable_all().build()?.block_on(run())
    })?.join().expect("native runtime thread panicked")
}
async fn run() -> anyhow::Result<()> {
    let input = common::input();
    let model = OpenAIClient::new(OpenAIConfig::compatible(common::env("FOUR_KEY"),
        format!("{}/v1", common::env("FOUR_ORIGIN")), input.model))?;
    let mut builder = LlmAgentBuilder::new("four_area").instruction(input.system).model(Arc::new(model))
        .max_iterations(input.max_model_requests as u32).generate_content_config(GenerateContentConfig {
            temperature: Some(0.0), max_output_tokens: Some(input.output_tokens as i32), ..Default::default()
        });
    let durable=std::env::var("FOUR_NATIVE_MODE").as_deref()==Ok("durable");
    for spec in input.tools {
        if durable && spec.name=="update_ticket" {builder=builder.require_tool_confirmation("update_ticket");}
        builder = builder.tool(Arc::new(Remote(spec)));
    }
    if durable {return run_durable(common::input(),builder.build()?).await;}
    let sessions = Arc::new(InMemorySessionService::new());
    sessions.create(CreateRequest { app_name: "four_area".into(), user_id: "operator".into(),
        session_id: Some(input.case_id), state: HashMap::new() }).await?;
    let runner = adk_runner::Runner::builder().app_name("four_area").agent(Arc::new(builder.build()?))
        .session_service(sessions as Arc<dyn SessionService>)
        .run_config(RunConfig::builder().streaming_mode(StreamingMode::None).build()).build()?;
    let mut stream = runner.run_with_config(UserId::new("operator")?, SessionId::new(common::input().case_id)?,
        Content::new("user").with_text(input.prompt), None).await?;
    let mut text = String::new();
    let mut completed = true;
    while let Some(item) = stream.next().await {
        match item {
            Ok(event) => if let Some(content) = event.llm_response.content {
                for part in content.parts { if let Part::Text { text: value } = part { text = value; } }
            },
            Err(_) => { completed = false; break; }
        }
    }
    common::output(&text, completed);
    Ok(())
}

async fn run_durable(input:common::Input,agent:adk_agent::LlmAgent)->anyhow::Result<()> {
    use adk_core::{ApprovalScope,ApprovalStore,NewRun,ToolApproval};
    use adk_server::background::{DurableWorker,DurableWorkerConfig};
    use adk_session::{SqliteApprovalStore,GetRequest};
    let directory=input.native_dir.join("adk-stores");std::fs::create_dir_all(&directory)?;
    let stores=adk_durability_gates::Backend::sqlite(&directory).open().await;
    let approvals=Arc::new(SqliteApprovalStore::new(&format!("sqlite://{}?mode=rwc",directory.join("approvals.db").display())).await?);
    approvals.migrate().await?;
    let run_meta=input.native_dir.join("adk-run.json");
    let resumed=std::env::var("FOUR_ROLE").as_deref()==Ok("resume");
    let run_id=if resumed {serde_json::from_slice::<serde_json::Value>(&std::fs::read(&run_meta)?)?["run_id"].as_str().unwrap().to_owned()} else {
        let enqueued=stores.runs.enqueue(NewRun::new(&input.case_id,"four_area","operator","four_area",serde_json::json!(input.prompt)).with_session_id(&input.case_id)).await?;
        let id=enqueued.record().expect("created run").run_id.clone();common::save_native("adk-run.json",&serde_json::json!({"run_id":id}));id
    };
    let config=RunConfig::builder().streaming_mode(StreamingMode::None).approval_store(approvals.clone()).build();
    let runner=adk_runner::Runner::builder().app_name("four_area").agent(Arc::new(agent))
        .session_service(stores.sessions.clone()).action_ledger(stores.ledger.clone()).durable_run_store(stores.runs.clone()).run_config(config).build()?;
    let worker=DurableWorker::new(stores.runs.clone()).with_agent("four_area",Arc::new(runner)).with_config(DurableWorkerConfig::default()
        .with_worker_id(if resumed{"resume"}else{"prepare"}).with_queue(&input.case_id).with_lease_ttl(std::time::Duration::from_secs(2))
        .with_poll_interval(std::time::Duration::from_millis(100)).with_max_concurrent_runs(1)).spawn();
    let scope=ApprovalScope::new("four_area","operator",&input.case_id);
    let mut final_record;
    loop {
        let pending=approvals.pending(&scope).await?;
        if !pending.is_empty() {
            if !resumed && std::env::var("FOUR_FAULT").as_deref()==Ok("approval_changed_args") {
                common::save_native("approval-receipt.json",&serde_json::to_value(&pending)?);
                common::park("native_approval_pending").await;
            }
            for entry in pending {approvals.decide(&scope,&entry.fingerprint,ToolApproval::approve()).await?;}
            stores.runs.wake(&run_id).await?;
        }
        final_record=stores.runs.get(&run_id).await?.expect("native run exists");
        if final_record.state.is_terminal(){break;}
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    worker.shutdown().await;
    let session=stores.sessions.get(GetRequest{app_name:"four_area".into(),user_id:"operator".into(),session_id:input.case_id,num_recent_events:None,after:None}).await?;
    let events=session.events().all();
    let mut text=String::new();
    for event in &events {if let Some(content)=&event.llm_response.content {for part in &content.parts {if let Part::Text{text:value}=part {text=value.clone();}}}}
    let unknown=serde_json::to_string(&events)?.contains("outcome_unknown");
    common::diagnostic(&text,final_record.state==adk_core::RunState::Completed,serde_json::json!({"status":final_record.state,"unknown_effect_observed":unknown,"run":final_record,"profile":"SQLite DurableWorker+ActionLedger+ApprovalStore","native_spend_ledger":false}));
    Ok(())
}
