//! Shared evaluation transport. It never drives the agent or grants permissions.
use serde::Deserialize;
use serde_json::{json, Value};
use std::{path::PathBuf, time::Duration, io::Write, sync::atomic::{AtomicUsize, Ordering}};

#[derive(Clone, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
    pub effect: String,
}

#[derive(Clone, Deserialize)]
pub struct Input {
    pub case_id: String,
    pub system: String,
    pub prompt: String,
    pub tools: Vec<ToolSpec>,
    pub model: String,
    pub output_tokens: u32,
    pub max_model_requests: usize,
    pub max_tool_calls: usize,
    pub native_dir: PathBuf,
}

pub fn input() -> Input {
    serde_json::from_slice(&std::fs::read(env("FOUR_INPUT")).expect("evaluation input")).expect("evaluation input schema")
}

pub fn env(name: &str) -> String {
    std::env::var(name).expect("evaluation environment missing")
}

pub fn spec(name: &str) -> ToolSpec {
    input().tools.into_iter().find(|tool| tool.name == name).expect("tool not granted")
}

pub async fn call(name: &str, arguments: Value) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
    static ORDINAL: AtomicUsize = AtomicUsize::new(0);
    let ordinal = ORDINAL.fetch_add(1, Ordering::SeqCst) + 1;
    if std::env::var("FOUR_FAULT").as_deref() == Ok("before_tool_kill")
        && std::env::var("FOUR_ROLE").as_deref() == Ok("prepare") && ordinal == 2 {
        park("before_tool_dispatch").await;
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()?;
    Ok(client.post(format!("{}/tool", env("FOUR_ORIGIN")))
        .bearer_auth(env("FOUR_KEY"))
        .json(&json!({"name": name, "arguments": arguments}))
        .send().await?.error_for_status()?.json().await?)
}

pub fn save_native(name: &str, value: &Value) {
    let directory = input().native_dir;
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join(name);
    let temporary = path.with_extension("tmp");
    let mut file = std::fs::File::create(&temporary).unwrap();
    file.write_all(&serde_json::to_vec(value).unwrap()).unwrap();
    file.sync_all().unwrap();
    std::fs::rename(temporary, path).unwrap();
}

pub async fn park(boundary: &str) {
    save_native("fault-ready.json", &json!({"boundary": boundary}));
    loop { tokio::time::sleep(Duration::from_millis(50)).await; }
}

pub fn diagnostic(text: &str, completed: bool, native: Value) {
    println!("{}", json!({"final_text": text, "completed": completed, "native": native}));
}

pub fn output(text: &str, completed: bool) {
    println!("{}", json!({"final_text": text, "completed": completed}));
}
