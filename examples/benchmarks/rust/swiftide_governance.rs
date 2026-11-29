//! Native ApprovalRequired + DefaultContext history across real OS processes.
//! Host-owned checkpoint files; no claim of an atomic action/approval ledger.
use std::{borrow::Cow,collections::HashMap,io::Write,path::{Path,PathBuf},process::{Command,Stdio},time::{Duration,Instant}};
use swiftide::{agents::{Agent,DefaultContext,StopReason,tools::control::ApprovalRequired},chat_completion::{ChatCompletion,ChatCompletionRequest,ChatCompletionResponse,ChatMessage,Tool,ToolCall,ToolSpec,ToolOutput,errors::{LanguageModelError,ToolError}},traits::{AgentContext,ToolFeedback}};
use serde_json::json;
fn sync(path:&Path,data:&[u8]){let mut f=std::fs::File::create(path).unwrap();f.write_all(data).unwrap();f.sync_all().unwrap();}
#[derive(Clone)]struct Script;
#[async_trait::async_trait]
impl ChatCompletion for Script{
    async fn complete(&self,request:&ChatCompletionRequest<'_>)->Result<ChatCompletionResponse,LanguageModelError>{
        if request.messages().iter().any(|m|matches!(m,ChatMessage::ToolOutput(_,ToolOutput::Text(_)))) {
            return Ok(ChatCompletionResponse{message:Some("391".into()),..Default::default()});
        }
        Ok(ChatCompletionResponse{tool_calls:Some(vec![ToolCall::builder().id("pending-exact").name("multiply").args("{\"a\":17,\"b\":23}").build().unwrap()]),..Default::default()})
    }
}
#[derive(Clone)]struct Multiply{root:PathBuf}
#[async_trait::async_trait]
impl Tool for Multiply{
    fn name(&self)->Cow<'_,str>{"multiply".into()}
    fn tool_spec(&self)->ToolSpec{ToolSpec{name:"multiply".into(),description:"Multiply two integers".into(),parameters_schema:Some(serde_json::from_value(json!({"type":"object","properties":{"a":{"type":"integer"},"b":{"type":"integer"}},"required":["a","b"],"additionalProperties":false})).unwrap())}}
    async fn invoke(&self,_:&dyn AgentContext,call:&ToolCall)->Result<ToolOutput,ToolError>{
        let args:serde_json::Value=serde_json::from_str(call.args().unwrap())?;assert_eq!(args,json!({"a":17,"b":23}));
        let mut file=std::fs::OpenOptions::new().append(true).create(true).open(self.root.join("effects")).unwrap();writeln!(file,"391").unwrap();file.sync_all().unwrap();Ok("391".into())
    }
}
#[tokio::test]
async fn swiftide_checkpoint_child(){
    let Ok(directory)=std::env::var("SWIFTIDE_CONTROL_DIR")else{return};let root=Path::new(&directory);let mode=std::env::var("SWIFTIDE_CONTROL_MODE").unwrap();
    let state=root.join("history.json");let mut context=DefaultContext::default();
    let mut pending=None;
    if mode!="prepare"{
        let saved:serde_json::Value=serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
        let history:Vec<ChatMessage>=serde_json::from_value(saved["messages"].clone()).unwrap();
        context.with_existing_messages(history).await.unwrap();
        let mut call:ToolCall=serde_json::from_value(saved["pending"].clone()).unwrap();
        if mode=="wrong"{call.with_args(Some("{\"a\":17,\"b\":24}".into()));}
        context.with_tool_feedback(HashMap::from([(call.clone(),ToolFeedback::approved())]));pending=Some(call);
    }
    let mut agent=Agent::builder().llm(&Script).context(context).no_system_prompt().without_default_stop_tool().tools([ApprovalRequired::new(Multiply{root:root.into()})]).limit(3).build().unwrap();
    let outcome=if mode=="prepare"{agent.query("Multiply 17 by 23").await}else{agent.run().await};
    if mode=="wrong"{
        assert!(matches!(outcome,Err(swiftide::agents::errors::AgentError::UnfulfilledToolCalls)),"changed feedback must fail closed");
        assert!(!root.join("effects").exists());
        assert!(agent.history().await.unwrap().iter().any(|message|matches!(message,ChatMessage::Assistant(_,Some(calls)) if calls.iter().any(|call|call.args()==Some("{\"a\":17,\"b\":23}")))));
        return;
    }
    outcome.unwrap();
    if mode=="prepare"{
        let Some(StopReason::FeedbackRequired{tool_call,..})=agent.stop_reason()else{panic!("native approval must hold the call")};
        assert!(!root.join("effects").exists());
        if mode=="prepare"{
            sync(&state,&serde_json::to_vec(&json!({"messages":agent.history().await.unwrap(),"pending":tool_call})).unwrap());sync(&root.join("ready"),b"checkpoint-synced");
            loop{tokio::time::sleep(Duration::from_millis(50)).await;}
        }
    }else{
        let _=pending;
        // Persist only the approved completed history. The raw pending call is
        // retained as a feedback key; the native context must not rerun it.
        let saved:serde_json::Value=serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
        sync(&state,&serde_json::to_vec(&json!({"messages":agent.history().await.unwrap(),"pending":saved["pending"]})).unwrap());
    }
}
#[test]
fn real_process_native_approval_survives_checkpoint_and_changed_args_do_not_authorize(){
    let directory=tempfile::tempdir().unwrap();let start=|mode:&str|Command::new(std::env::current_exe().unwrap()).args(["--exact","swiftide_checkpoint_child","--nocapture"]).env("SWIFTIDE_CONTROL_DIR",directory.path()).env("SWIFTIDE_CONTROL_MODE",mode).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn().unwrap();
    let mut child=start("prepare");let deadline=Instant::now()+Duration::from_secs(15);
    while !directory.path().join("ready").exists(){assert!(Instant::now()<deadline);assert!(child.try_wait().unwrap().is_none());std::thread::sleep(Duration::from_millis(20));}
    child.kill().unwrap();assert!(!child.wait().unwrap().success());assert!(!directory.path().join("effects").exists());
    assert!(start("wrong").wait().unwrap().success());assert!(!directory.path().join("effects").exists());
    assert!(start("approved").wait().unwrap().success());assert!(start("approved").wait().unwrap().success());
    assert_eq!(std::fs::read_to_string(directory.path().join("effects")).unwrap(),"391\n");
}
