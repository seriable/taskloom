//! Shared evaluation plumbing only. Agent/model control stays in each framework.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

pub const SYSTEM: &str = "Use the multiply tool for every multiplication. Return only the final integer, with no prose. Never call tools other than multiply.";
pub const DESCRIPTION: &str = "Multiply two bounded integers.";
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Args { pub a: i64, pub b: i64 }
pub fn schema() -> Value {
    json!({"type":"object","properties":{"a":{"type":"integer","minimum":-1000000,"maximum":1000000},"b":{"type":"integer","minimum":-1000000,"maximum":1000000}},"required":["a","b"],"additionalProperties":false})
}
pub fn env(name: &str) -> String { std::env::var(name).expect("benchmark environment missing") }
pub async fn tool(args: Args) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
    if !(-1_000_000..=1_000_000).contains(&args.a) || !(-1_000_000..=1_000_000).contains(&args.b) { return Err("tool integer outside frozen bound".into()); }
    let client = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(10)).build()?;
    Ok(client.post(format!("{}/tool", env("BENCH_ORIGIN"))).bearer_auth(env("BENCH_KEY")).json(&args).send().await?.error_for_status()?.json().await?)
}
pub fn output(text: &str, completed: bool) { println!("{}", json!({"final_text":text,"completed":completed})); }
