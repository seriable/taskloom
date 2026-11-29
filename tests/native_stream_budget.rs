#![cfg(all(feature = "openai", feature = "runtime"))]

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};
use taskloom::gateway::{ModelPrice, PriceTable};
use taskloom::native_providers::{NativeProtocol, NativeProvider};
use taskloom::runtime::*;
use taskloom::{Gateway, GatewayConfig, GatewayTransport};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn sse_server(body: String) -> (String, tokio::task::JoinHandle<Value>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let request = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            let mut bytes = Vec::new();
            loop {
                let mut buf = [0; 4096];
                let size = socket.read(&mut buf).await.unwrap();
                assert_ne!(size, 0);
                bytes.extend_from_slice(&buf[..size]);
                assert!(bytes.len() <= 1024 * 1024);
                if let Some(end) = bytes.windows(4).position(|v| v == b"\r\n\r\n") {
                    let headers = std::str::from_utf8(&bytes[..end]).unwrap();
                    let length = headers
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse::<usize>().unwrap())
                        })
                        .unwrap();
                    if bytes.len() >= end + 4 + length {
                        break serde_json::from_slice::<Value>(&bytes[end + 4..end + 4 + length])
                            .unwrap();
                    }
                }
            }
        })
        .await
        .unwrap();
        let header = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        socket.write_all(header.as_bytes()).await.unwrap();
        socket.write_all(body.as_bytes()).await.unwrap();
        socket.shutdown().await.unwrap();
        request
    });
    (format!("http://{address}"), task)
}

fn sse(value: Value) -> String {
    format!("data: {value}\n\n")
}

async fn execute(body: String) -> (RunState, Value, usize, u64) {
    execute_protocol(NativeProtocol::Azure, body).await
}

async fn execute_protocol(protocol: NativeProtocol, body: String) -> (RunState, Value, usize, u64) {
    let (mut url, server) = sse_server(body).await;
    if protocol == NativeProtocol::Azure {
        url.push_str("/openai/deployments/test-model/chat/completions?api-version=2024-10-21");
    }
    let gateway = Arc::new(Gateway::new(GatewayConfig {
        prices: PriceTable::new([ModelPrice::new("test-model", 1.0, 1.0)]),
        ..Default::default()
    }));
    let ceiling = gateway.model_profile("test-model").context_window as u64 + 64;
    let model = GatewayTransport::new(
        gateway,
        NativeProvider::new(protocol, url, "fixture-key")
            .unwrap()
            .with_streaming_turns(true),
    )
    .with_transient_attempts(1);
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let mut tools = ToolRegistry::new();
    tools.register(FnTool::new(ToolDefinition {
        name: "write".into(), description: "A test effect that must never execute for an invalid stream.".into(),
        effect: ToolEffect::NonIdempotent, permissions: BTreeSet::from(["write".into()]),
        input_schema: json!({"type":"object","properties":{"n":{"type":"integer"}},"required":["n"],"additionalProperties":false}),
    }, move |_: Value, _: ToolContext| {
        let counter = counter.clone();
        async move { counter.fetch_add(1, Ordering::SeqCst); Ok(json!(true)) }
    })).unwrap();
    let agent = AgentLoop::new(&model, &tools, "test-model")
        .with_policy(ToolPolicy::default().allow("write").grant("write"))
        .with_output_tokens(64)
        .with_limits(RunLimits {
            max_steps: 1,
            max_cost_micros: Some(1_000_000_000),
            ..Default::default()
        });
    let dir = tempfile::tempdir().unwrap();
    let store = FileRunStore::new(dir.path());
    let state = DurableAgent::new(&agent, &store)
        .with_approvals(ApprovalPolicy {
            non_idempotent: false,
            ..Default::default()
        })
        .start("stream-budget", vec![Message::user("request a write")])
        .await
        .unwrap();
    // This also checks the accounting survived a durable checkpoint, rather
    // than only inspecting the in-memory reservation object.
    let saved = store.inspect("stream-budget").await.unwrap().unwrap();
    assert_eq!(state.report.budget, saved.report.budget);
    let wire = tokio::time::timeout(std::time::Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
    if protocol == NativeProtocol::Azure {
        assert_eq!(wire["stream"], true);
    }
    (state, wire, calls.load(Ordering::SeqCst), ceiling)
}

#[tokio::test]
async fn provisional_usage_then_eof_keeps_full_uncertain_reservation_and_never_dispatches_tool() {
    let body = sse(
        json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"effect-1","type":"function","function":{"name":"write","arguments":"{\"n\":1}"}}]},"finish_reason":null}],"usage":{"prompt_tokens":11,"completion_tokens":3}}),
    );
    let (state, _, effects, ceiling) = execute(body).await;
    assert_ne!(state.report.stop_reason, StopReason::Completed);
    assert_eq!(effects, 0);
    assert_eq!(state.report.tool_calls, 0);
    assert_eq!(state.report.budget.committed_micros, ceiling);
    assert_eq!(state.report.budget.uncertain_micros, ceiling);
    assert_eq!(state.report.budget.uncertain_attempts, 1);
    assert_eq!(state.report.budget.in_flight_attempts, 0);
}

#[tokio::test]
async fn final_usage_with_malformed_tool_arguments_settles_known_cost_and_never_executes() {
    let body = [
        sse(json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"effect-1","type":"function","function":{"name":"write","arguments":"{"}}]},"finish_reason":"tool_calls"}]})),
        sse(json!({"choices":[],"usage":{"prompt_tokens":11,"completion_tokens":3}})),
        "data: [DONE]\n\n".into(),
    ].concat();
    let (state, _, effects, _) = execute(body).await;
    assert_ne!(state.report.stop_reason, StopReason::Completed);
    assert_eq!(effects, 0);
    assert_eq!(state.report.tool_calls, 0);
    assert_eq!(state.report.budget.committed_micros, 14);
    assert_eq!(state.report.budget.uncertain_micros, 0);
    assert_eq!(state.report.budget.uncertain_attempts, 0);
}

#[tokio::test]
async fn illegal_post_terminal_gemini_event_cannot_replace_final_bill_with_zero() {
    let body = [
        sse(json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"answer"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":11,"candidatesTokenCount":3}})),
        sse(json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"illegal second answer"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":0,"candidatesTokenCount":0}})),
    ].concat();
    let (state, _, effects, ceiling) = execute_protocol(NativeProtocol::Gemini, body).await;
    assert_ne!(state.report.stop_reason, StopReason::Completed);
    assert_eq!(effects, 0);
    assert_eq!(state.report.tool_calls, 0);
    // Keeping the first confirmed final bill or retaining the entire unknown
    // ceiling is conservative; settling the unvalidated replacement is not.
    assert!(
        state.report.budget.committed_micros == 14
            || state.report.budget.committed_micros == ceiling
    );
    assert_ne!(state.report.budget.committed_micros, 0);
}

#[tokio::test]
async fn null_final_azure_usage_cannot_upgrade_interim_counters_to_a_final_bill() {
    let body = [
        sse(json!({"choices":[{"index":0,"delta":{"content":"answer"},"finish_reason":null}],"usage":{"prompt_tokens":11,"completion_tokens":3}})),
        sse(json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})),
        sse(json!({"choices":[],"usage":null})),
        "data: [DONE]\n\n".into(),
    ].concat();
    let (state, _, effects, ceiling) = execute(body).await;
    assert_eq!(effects, 0);
    assert_eq!(state.report.budget.committed_micros, ceiling);
    assert_eq!(state.report.budget.uncertain_micros, ceiling);
    assert_eq!(state.report.budget.uncertain_attempts, 1);
}
