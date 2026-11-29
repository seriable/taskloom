//! Native Rig state plus an explicitly host-owned approval gate.
//! Tests a real killed process at a completed checkpoint, not unknown writes.
use std::{collections::BTreeSet,io::Write,path::Path,process::{Command,Stdio},time::{Duration,Instant}};
use rig_agent::run::{AgentRun,AgentRunStep,ModelTurn,PendingToolCall,TurnPolicy};
use rig_core::{completion::CompletionRequest,message::{AssistantContent,ToolCall,ToolFunction,ToolName},test_utils::{MockCompletionModel,MockTurn},tool::{ToolOutput,ToolResult}};
use serde_json::json;

fn sync(path:&Path,data:&[u8]) {let mut file=std::fs::File::create(path).unwrap();file.write_all(data).unwrap();file.sync_all().unwrap();}

#[test]
fn rig_checkpoint_child() {
    let Ok(directory)=std::env::var("RIG_CONTROL_DIR") else{return};let root=Path::new(&directory);
    let state=root.join("run.json");let mode=std::env::var("RIG_CONTROL_MODE").unwrap();
    if mode=="prepare" {
        let mut run=AgentRun::new("Multiply 17 by 23").max_turns(3);
        assert!(matches!(run.next_step().unwrap(),AgentRunStep::CallModel{..}));
        let model=MockCompletionModel::from_turns([MockTurn::from_contents([AssistantContent::ToolCall(ToolCall::from_wire("pending-exact",ToolFunction::new(ToolName::new("multiply".to_owned()).unwrap(),json!({"a":17,"b":23}))))])]);
        let response=tokio::runtime::Runtime::new().unwrap().block_on(model.call(CompletionRequest::new("Multiply 17 by 23"))).unwrap();
        run.model_response(ModelTurn::new(response.head(),response.choice.clone(),response.usage,TurnPolicy::new(BTreeSet::from(["multiply".into()]),None,None).unwrap(),response.raw.clone())).unwrap();
        assert!(matches!(run.next_step().unwrap(),AgentRunStep::CallTools{..}));
        sync(&state,&serde_json::to_vec(&run).unwrap());sync(&root.join("ready"),b"checkpoint-synced");
        loop{std::thread::sleep(Duration::from_millis(50));}
    }
    let mut run:AgentRun=serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
    match run.next_step().unwrap() {
        AgentRunStep::CallTools{calls}=>{
            assert_eq!(calls.len(),1);
            let PendingToolCall::Execute(call)=calls.into_iter().next().unwrap() else{panic!("pending executable call required")};
            assert_eq!(call.name().to_string(),"multiply");assert_eq!(call.arguments(),json!({"a":17,"b":23}));
            if mode!="approved"{return;}
            // This binding/decision is evaluation host code, not a Rig approval store.
            let mut effect=std::fs::OpenOptions::new().append(true).create(true).open(root.join("effects")).unwrap();
            writeln!(effect,"391").unwrap();effect.sync_all().unwrap();
            run.answer(call.answer(ToolResult::success(ToolOutput::text("391")))).unwrap();
            sync(&state,&serde_json::to_vec(&run).unwrap());
        }
        AgentRunStep::CallModel{..}=>assert_eq!(mode,"approved"),
        other=>panic!("unexpected resumed step: {other:?}"),
    }
}

#[test]
fn real_process_pending_call_is_held_then_resumed_without_repeating_completed_tool() {
    let directory=tempfile::tempdir().unwrap();
    let child=|mode:&str|{Command::new(std::env::current_exe().unwrap()).args(["--exact","rig_checkpoint_child","--nocapture"]).env("RIG_CONTROL_DIR",directory.path()).env("RIG_CONTROL_MODE",mode).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn().unwrap()};
    let mut initial=child("prepare");let deadline=Instant::now()+Duration::from_secs(15);
    while !directory.path().join("ready").exists(){assert!(Instant::now()<deadline,"native checkpoint timeout");assert!(initial.try_wait().unwrap().is_none(),"checkpoint process exited early");std::thread::sleep(Duration::from_millis(20));}
    initial.kill().unwrap();assert!(!initial.wait().unwrap().success());
    assert!(!directory.path().join("effects").exists());
    assert!(child("denied").wait().unwrap().success());assert!(!directory.path().join("effects").exists());
    assert!(child("approved").wait().unwrap().success());
    assert_eq!(std::fs::read_to_string(directory.path().join("effects")).unwrap(),"391\n");
    assert!(child("approved").wait().unwrap().success());
    assert_eq!(std::fs::read_to_string(directory.path().join("effects")).unwrap(),"391\n");
}
