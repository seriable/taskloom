#![cfg(all(feature = "native-credentials", feature = "runtime"))]
//! Actual owned HTTP wire controls. These fixtures do not contact AWS or GCP.
use ring::hmac;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, time::Duration};
use taskloom::{
    native_providers::{auth::NativeAuth, NativeProtocol, NativeProvider},
    runtime::{Message, ModelRequest, ToolDefinition, ToolEffect},
    Streaming,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Observed {
    path: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

async fn serve(
    response: Vec<u8>,
    mime: &'static str,
) -> (String, tokio::task::JoinHandle<Observed>) {
    serve_wire(response, mime, true).await
}
async fn serve_wire(
    response: Vec<u8>,
    mime: &'static str,
    graceful_end: bool,
) -> (String, tokio::task::JoinHandle<Observed>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (mut socket, _) = tokio::time::timeout(Duration::from_secs(10), listener.accept())
            .await
            .unwrap()
            .unwrap();
        let mut bytes = Vec::new();
        let end = loop {
            let mut part = [0; 4096];
            let n = socket.read(&mut part).await.unwrap();
            assert!(n > 0);
            bytes.extend_from_slice(&part[..n]);
            if let Some(at) = bytes.windows(4).position(|v| v == b"\r\n\r\n") {
                break at + 4;
            }
            assert!(bytes.len() < 65536);
        };
        let header = std::str::from_utf8(&bytes[..end]).unwrap();
        let path = header
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .to_owned();
        let headers = header
            .lines()
            .skip(1)
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_owned()))
            .collect::<BTreeMap<_, _>>();
        let length: usize = headers["content-length"].parse().unwrap();
        while bytes.len() < end + length {
            let mut part = [0; 4096];
            let n = socket.read(&mut part).await.unwrap();
            assert!(n > 0);
            bytes.extend_from_slice(&part[..n]);
        }
        let observed = Observed {
            path,
            headers,
            body: bytes[end..end + length].to_vec(),
        };
        let header = format!("HTTP/1.1 200 Fixture\r\nContent-Type: {mime}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n");
        if socket.write_all(header.as_bytes()).await.is_err() {
            return observed;
        }
        // Seven-byte HTTP chunks intentionally split binary preludes, headers,
        // JSON payloads and both CRC words. Yielding prevents one buffered send.
        for (index, chunk) in response.chunks(7).enumerate() {
            if socket
                .write_all(format!("{:X}\r\n", chunk.len()).as_bytes())
                .await
                .is_err()
                || socket.write_all(chunk).await.is_err()
                || socket.write_all(b"\r\n").await.is_err()
            {
                return observed;
            }
            if index % 16 == 0 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        }
        if graceful_end {
            let _ = socket.write_all(b"0\r\n\r\n").await;
        }
        observed
    });
    (base, task)
}
fn crc(bytes: &[u8]) -> u32 {
    let mut value = !0u32;
    for &byte in bytes {
        value ^= byte as u32;
        for _ in 0..8 {
            value = (value >> 1) ^ (0u32.wrapping_sub(value & 1) & 0xedb88320);
        }
    }
    !value
}
fn frame(event: &str, value: Value) -> Vec<u8> {
    let mut headers = Vec::new();
    for (name, value) in [
        (":message-type", "event"),
        (":event-type", event),
        (":content-type", "application/json"),
    ] {
        headers.push(name.len() as u8);
        headers.extend_from_slice(name.as_bytes());
        headers.push(7);
        headers.extend_from_slice(&(value.len() as u16).to_be_bytes());
        headers.extend_from_slice(value.as_bytes());
    }
    let body = serde_json::to_vec(&value).unwrap();
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&((16 + headers.len() + body.len()) as u32).to_be_bytes());
    bytes.extend_from_slice(&(headers.len() as u32).to_be_bytes());
    bytes.extend_from_slice(&crc(&bytes).to_be_bytes());
    bytes.extend_from_slice(&headers);
    bytes.extend_from_slice(&body);
    bytes.extend_from_slice(&crc(&bytes).to_be_bytes());
    bytes
}
fn frames() -> Vec<Vec<u8>> {
    vec![
        frame("messageStart", json!({"role":"assistant"})),
        frame(
            "contentBlockStart",
            json!({"contentBlockIndex":0,"start":{"toolUse":{"toolUseId":"call-1","name":"lookup"}}}),
        ),
        frame(
            "contentBlockDelta",
            json!({"contentBlockIndex":0,"delta":{"toolUse":{"input":"{\"q\":"}}}),
        ),
        frame(
            "contentBlockDelta",
            json!({"contentBlockIndex":0,"delta":{"toolUse":{"input":"1}"}}}),
        ),
        frame("contentBlockStop", json!({"contentBlockIndex":0})),
        frame("messageStop", json!({"stopReason":"tool_use"})),
        frame(
            "metadata",
            json!({"usage":{"inputTokens":7,"outputTokens":4}}),
        ),
    ]
}
fn request() -> ModelRequest {
    ModelRequest {
        label: "bedrock-stream-http".into(),
        model: "test-model".into(),
        messages: vec![Message::system("host"), Message::user("lookup")],
        tools: vec![ToolDefinition {
            name: "lookup".into(),
            description: "read only".into(),
            input_schema: json!({"type":"object","properties":{"q":{"type":"integer"}},"required":["q"],"additionalProperties":false}),
            effect: ToolEffect::ReadOnly,
            permissions: Default::default(),
        }],
        temperature: 0.0,
        max_output_tokens: 64,
    }
}
fn provider(base: &str, folder: &std::path::Path) -> NativeProvider {
    let path = folder.join("aws-credentials");
    std::fs::write(&path,"[fixture]\naws_access_key_id=AKIDFIXTURE\naws_secret_access_key=fixture-secret\naws_session_token=fixture-session\n").unwrap();
    NativeProvider::with_auth(
        NativeProtocol::Bedrock,
        base,
        NativeAuth::aws_shared_file("us-east-1", path, "fixture").unwrap(),
    )
    .unwrap()
}
fn mac(key: &[u8], data: &[u8]) -> Vec<u8> {
    hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), data)
        .as_ref()
        .to_vec()
}
fn expected_signature(observed: &Observed, path: &str) -> String {
    // Verify against captured wire bytes, independently of the provider signer.
    // The separate auth unit test compares that signer to a botocore vector.
    let stamp = &observed.headers["x-amz-date"];
    let day = &stamp[..8];
    let signed = "content-type;host;x-amz-content-sha256;x-amz-date;x-amz-security-token";
    let canonical_headers = signed
        .split(';')
        .map(|name| format!("{name}:{}\n", observed.headers[name]))
        .collect::<String>();
    let digest = hex::encode(Sha256::digest(&observed.body));
    let canonical = format!("POST\n{path}\n\n{canonical_headers}\n{signed}\n{digest}");
    let scope = format!("{day}/us-east-1/bedrock/aws4_request");
    let input = format!(
        "AWS4-HMAC-SHA256\n{stamp}\n{scope}\n{}",
        hex::encode(Sha256::digest(canonical.as_bytes()))
    );
    let key = mac(b"AWS4fixture-secret", day.as_bytes());
    let key = mac(&key, b"us-east-1");
    let key = mac(&key, b"bedrock");
    let key = mac(&key, b"aws4_request");
    hex::encode(mac(&key, input.as_bytes()))
}

#[tokio::test]
async fn actual_binary_http_chunks_assemble_tool_and_sigv4_binds_stream_path() {
    assert_eq!(crc(b"123456789"), 0xcbf43926);
    let (base, server) = serve(frames().concat(), "application/vnd.amazon.eventstream").await;
    let folder = tempfile::tempdir().unwrap();
    let provider = provider(&base, folder.path());
    let reply = provider
        .converse_stream(&request(), Streaming::default())
        .await
        .unwrap();
    let usage = reply.usage.unwrap();
    assert_eq!(usage.prompt_tokens, Some(7));
    assert_eq!(usage.completion_tokens, Some(4));
    let turn = reply.turn.unwrap();
    assert_eq!(turn.tool_calls.len(), 1);
    assert_eq!(turn.tool_calls[0].id, "call-1");
    assert_eq!(turn.tool_calls[0].name, "lookup");
    assert_eq!(turn.tool_calls[0].arguments, json!({"q":1}));
    let observed = server.await.unwrap();
    assert_eq!(observed.path, "/model/test-model/converse-stream");
    assert_eq!(
        observed.headers["x-amz-content-sha256"],
        hex::encode(Sha256::digest(&observed.body))
    );
    assert_eq!(observed.headers["x-amz-security-token"], "fixture-session");
    let signature = observed.headers["authorization"]
        .split("Signature=")
        .nth(1)
        .unwrap();
    assert_eq!(signature, expected_signature(&observed, &observed.path));
    assert_ne!(
        signature,
        expected_signature(&observed, "/model/test-model/converse")
    );
    let body: Value = serde_json::from_slice(&observed.body).unwrap();
    assert_eq!(body["toolConfig"]["tools"][0]["toolSpec"]["name"], "lookup");
}

#[tokio::test]
async fn corrupt_crc_truncated_frame_and_wrong_mime_never_return_a_tool_turn() {
    let mut corrupt = frames();
    let last = corrupt[3].len() - 1;
    corrupt[3][last] ^= 1;
    let mut truncated = frames().concat();
    truncated.truncate(truncated.len() - 3);
    for (wire, mime) in [
        (corrupt.concat(), "application/vnd.amazon.eventstream"),
        (truncated, "application/vnd.amazon.eventstream"),
        (frames().concat(), "text/event-stream"),
    ] {
        let (base, server) = serve(wire, mime).await;
        let folder = tempfile::tempdir().unwrap();
        let reply = provider(&base, folder.path())
            .converse_stream(&request(), Streaming::default())
            .await;
        if let Ok(reply) = reply {
            assert!(
                reply.turn.is_err(),
                "invalid wire yielded usable tool calls"
            );
        }
        assert_eq!(
            server.await.unwrap().path,
            "/model/test-model/converse-stream"
        );
    }
}

#[tokio::test]
async fn transport_disconnect_before_and_after_final_usage_never_returns_tools() {
    for terminal_usage in [false, true] {
        let wire = if terminal_usage {
            frames().concat()
        } else {
            frames()[..6].concat()
        };
        let (base, server) = serve_wire(wire, "application/vnd.amazon.eventstream", false).await;
        let folder = tempfile::tempdir().unwrap();
        let reply = provider(&base, folder.path())
            .converse_stream(&request(), Streaming::default())
            .await;
        if terminal_usage {
            let reply = reply.unwrap();
            assert!(reply.turn.is_err());
            assert_eq!(reply.usage.unwrap().prompt_tokens, Some(7));
        } else {
            assert!(reply.is_err());
        }
        server.await.unwrap();
    }
}

#[tokio::test]
async fn adc_refresh_authenticates_exact_vertex_sse_action_and_query() {
    let token = json!({"access_token":"fixture-access","token_type":"Bearer","expires_in":3600});
    let (token_base, token_server) =
        serve(token.to_string().into_bytes(), "application/json").await;
    let events = format!(
        "data: {}\n\ndata: {}\n\n",
        json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"done"}]}}]}),
        json!({"candidates":[{"index":0,"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":3,"candidatesTokenCount":1}})
    );
    let (base, server) = serve(events.into_bytes(), "text/event-stream").await;
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("adc.json");
    std::fs::write(&path,json!({"type":"authorized_user","client_id":"fixture-client","client_secret":"fixture-secret","refresh_token":"fixture-refresh","token_uri":format!("{token_base}/token")}).to_string()).unwrap();
    let provider = NativeProvider::with_auth(
        NativeProtocol::Vertex,
        format!("{base}/v1/projects/p/locations/local/publishers/google"),
        NativeAuth::vertex_adc(path).unwrap(),
    )
    .unwrap();
    let reply = provider
        .converse_stream(&request(), Streaming::default())
        .await
        .unwrap();
    assert_eq!(reply.turn.unwrap().content, "done");
    assert_eq!(reply.usage.unwrap().prompt_tokens, Some(3));
    let observed = server.await.unwrap();
    assert_eq!(observed.path,"/v1/projects/p/locations/local/publishers/google/models/test-model:streamGenerateContent?alt=sse");
    assert_eq!(observed.headers["authorization"], "Bearer fixture-access");
    let token = token_server.await.unwrap();
    assert_eq!(token.path, "/token");
    assert!(String::from_utf8_lossy(&token.body).contains("grant_type=refresh_token"));
}
