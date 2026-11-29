#![cfg(feature = "native-credentials")]
//! Owned HTTP fixtures exercise authentication dispatch, not real cloud accounts.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use taskloom::{
    native_providers::{
        auth::{NativeAuth, NativeAuthConfig},
        NativeProtocol, NativeProvider,
    },
    ChatRequest, Provider,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

type Observation = Arc<Mutex<Vec<(BTreeMap<String, String>, Vec<u8>)>>>;
async fn server(replies: Vec<(u16, Value)>) -> (String, Observation, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let observed = Arc::new(Mutex::new(Vec::new()));
    let saved = observed.clone();
    let task = tokio::spawn(async move {
        for (status, value) in replies {
            let (mut socket, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
                .await
                .unwrap()
                .unwrap();
            let mut bytes = Vec::new();
            let (end, headers) = loop {
                let mut buf = [0; 4096];
                let n = socket.read(&mut buf).await.unwrap();
                assert!(n > 0);
                bytes.extend_from_slice(&buf[..n]);
                if let Some(at) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&bytes[..at])
                        .lines()
                        .skip(1)
                        .filter_map(|l| l.split_once(':'))
                        .map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_owned()))
                        .collect::<BTreeMap<_, _>>();
                    break (at + 4, headers);
                }
                assert!(bytes.len() < 65536);
            };
            let length = headers["content-length"].parse::<usize>().unwrap();
            while bytes.len() < end + length {
                let mut buf = [0; 4096];
                let n = socket.read(&mut buf).await.unwrap();
                assert!(n > 0);
                bytes.extend_from_slice(&buf[..n]);
            }
            saved
                .lock()
                .unwrap()
                .push((headers, bytes[end..end + length].to_vec()));
            let body = value.to_string();
            socket.write_all(format!("HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
        }
    });
    (endpoint, observed, task)
}
fn request() -> ChatRequest {
    ChatRequest {
        model: "fixture-model".into(),
        system_prompt: "fixture".into(),
        user_prompt: "hello".into(),
        images: vec![],
        temperature: 0.0,
        max_output_tokens: Some(32),
        json: false,
        schema: None,
        schema_name: "fixture".into(),
        seed: None,
    }
}
fn write_adc(path: &std::path::Path, uri: &str, refresh: &str) {
    std::fs::write(path,json!({"type":"authorized_user","client_id":"fixture-client","client_secret":"fixture-client-secret","refresh_token":refresh,"token_uri":uri}).to_string()).unwrap();
}

#[tokio::test]
async fn bedrock_dispatch_is_signed_and_shared_source_rotation_is_observed() {
    let response = json!({"stopReason":"end_turn","output":{"message":{"role":"assistant","content":[{"text":"ok"}]}},"usage":{"inputTokens":2,"outputTokens":1}});
    let (endpoint, observed, server) = server(vec![(200, response.clone()), (200, response)]).await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("credentials");
    std::fs::write(&file,"[reviewed]\naws_access_key_id=FIRST\naws_secret_access_key=first-secret\naws_session_token=first-session\n").unwrap();
    let auth = NativeAuth::aws_shared_file("us-east-1", &file, "reviewed").unwrap();
    let identity = auth.identity();
    let provider =
        NativeProvider::with_auth(NativeProtocol::Bedrock, &endpoint, auth.clone()).unwrap();
    provider.complete(&request(), None).await.unwrap();
    std::fs::write(&file,"[reviewed]\naws_access_key_id=SECOND\naws_secret_access_key=second-secret\naws_session_token=second-session\n").unwrap();
    provider.complete(&request(), None).await.unwrap();
    server.await.unwrap();
    assert_eq!(identity, auth.identity());
    let saved = observed.lock().unwrap();
    assert_eq!(saved.len(), 2);
    for ((headers, body), access) in saved.iter().zip(["FIRST", "SECOND"]) {
        assert!(
            headers["authorization"].starts_with(&format!("AWS4-HMAC-SHA256 Credential={access}/"))
        );
        assert_eq!(
            headers["x-amz-content-sha256"],
            hex::encode(Sha256::digest(body))
        );
        assert!(!String::from_utf8_lossy(body).contains("secret"));
    }
    assert_eq!(saved[0].0["x-amz-security-token"], "first-session");
    assert_eq!(saved[1].0["x-amz-security-token"], "second-session");
    assert!(!format!("{provider:?}{auth:?}").contains("secret"));
}

#[tokio::test]
async fn adc_refresh_is_cached_across_clones_and_invalidated_by_file_rotation() {
    let (uri, observed, server) = server(vec![
        (
            200,
            json!({"access_token":"token-first","token_type":"Bearer","expires_in":3600}),
        ),
        (
            200,
            json!({"access_token":"token-second","token_type":"Bearer","expires_in":3600}),
        ),
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("adc.json");
    write_adc(&file, &uri, "refresh-first");
    let auth = NativeAuth::vertex_adc(&file).unwrap();
    let cloned = auth.clone();
    let url = reqwest::Url::parse("http://127.0.0.1/models/fixture:generateContent").unwrap();
    let (first, second) = tokio::join!(
        auth.headers(NativeProtocol::Vertex, &url, b"{}"),
        cloned.headers(NativeProtocol::Vertex, &url, b"{}")
    );
    assert_eq!(first.unwrap()["authorization"], "Bearer token-first");
    assert_eq!(second.unwrap()["authorization"], "Bearer token-first");
    assert_eq!(observed.lock().unwrap().len(), 1);
    write_adc(&file, &uri, "refresh-second");
    assert_eq!(
        auth.headers(NativeProtocol::Vertex, &url, b"{}")
            .await
            .unwrap()["authorization"],
        "Bearer token-second"
    );
    server.await.unwrap();
    let saved = observed.lock().unwrap();
    assert_eq!(saved.len(), 2);
    assert!(String::from_utf8_lossy(&saved[0].1).contains("refresh_token=refresh-first"));
    assert!(String::from_utf8_lossy(&saved[1].1).contains("refresh_token=refresh-second"));
}

#[tokio::test]
async fn adc_authentication_reaches_generation_and_embedding_requests() {
    let (uri, tokens, token_server) = server(vec![(
        200,
        json!({"access_token":"fixture-access","token_type":"Bearer","expires_in":3600}),
    )])
    .await;
    let (endpoint,observed,model_server)=server(vec![(200,json!({"candidates":[{"finishReason":"STOP","content":{"role":"model","parts":[{"text":"ok"}]}}],"usageMetadata":{"promptTokenCount":2,"candidatesTokenCount":1}})),(200,json!({"predictions":[{"embeddings":{"values":[0.25,0.75],"statistics":{"token_count":3}}}]}))]).await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("adc.json");
    write_adc(&file, &uri, "refresh-fixture");
    let provider = NativeProvider::with_auth(
        NativeProtocol::Vertex,
        &endpoint,
        NativeAuth::vertex_adc(&file).unwrap(),
    )
    .unwrap();
    assert_eq!(
        provider.complete(&request(), None).await.unwrap().content,
        "ok"
    );
    let reply = provider
        .embed(&taskloom::EmbeddingRequest {
            model: "fixture-embedding".into(),
            inputs: vec!["hello".into()],
        })
        .await
        .unwrap();
    assert_eq!(reply.vectors, vec![vec![0.25, 0.75]]);
    token_server.await.unwrap();
    model_server.await.unwrap();
    assert_eq!(tokens.lock().unwrap().len(), 1);
    for (headers, _) in observed.lock().unwrap().iter() {
        assert_eq!(headers["authorization"], "Bearer fixture-access");
    }
}

#[tokio::test]
async fn rejected_refresh_redacts_secrets_and_never_dispatches_model_call() {
    let (uri, observed, token_server) =
        server(vec![(401, json!({"error":"fixture-secret-refresh-leak"}))]).await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("adc.json");
    write_adc(&file, &uri, "fixture-secret-refresh-leak");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let provider = NativeProvider::with_auth(
        NativeProtocol::Vertex,
        format!("http://{}", listener.local_addr().unwrap()),
        NativeAuth::vertex_adc(&file).unwrap(),
    )
    .unwrap();
    let error = provider.complete(&request(), None).await.unwrap_err();
    assert_eq!(error.kind(), "auth");
    assert!(!error.to_string().contains("fixture-secret-refresh-leak"));
    token_server.await.unwrap();
    assert_eq!(observed.lock().unwrap().len(), 1);
    assert!(
        tokio::time::timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err()
    );
}

#[test]
fn sources_require_explicit_compatible_protocols_and_regions_without_reading_files() {
    let config = NativeAuthConfig::AwsSharedFile {
        region: "us-east-1".into(),
        path: "missing-never-read".into(),
        profile: "reviewed".into(),
    };
    config.validate().unwrap();
    let auth = config.resolve().unwrap();
    assert!(NativeProvider::with_auth(
        NativeProtocol::Gemini,
        "https://generativelanguage.googleapis.com/v1beta",
        auth.clone()
    )
    .is_err());
    assert!(NativeProvider::with_auth(
        NativeProtocol::Bedrock,
        "https://bedrock-runtime.us-west-2.amazonaws.com",
        auth.clone()
    )
    .is_err());
    assert!(NativeProvider::with_auth(
        NativeProtocol::Bedrock,
        "https://evil.invalid",
        auth.clone()
    )
    .is_err());
    assert!(NativeProvider::with_auth(
        NativeProtocol::Bedrock,
        "https://bedrock-runtime.us-east-1.amazonaws.com",
        auth
    )
    .is_ok());
    assert!(NativeAuth::aws_environment("us-east-1/evil").is_err());
    let adc = NativeAuth::vertex_adc("missing-never-read").unwrap();
    assert!(NativeProvider::with_auth(
        NativeProtocol::Responses,
        "https://api.openai.com/v1",
        adc.clone()
    )
    .is_err());
    assert!(NativeProvider::with_auth(
        NativeProtocol::Vertex,
        "https://evil.invalid/v1",
        adc.clone()
    )
    .is_err());
    assert!(NativeProvider::with_auth(
        NativeProtocol::Vertex,
        "https://us-central1-aiplatform.googleapis.com.evil.invalid/v1",
        adc.clone()
    )
    .is_err());
    assert!(NativeProvider::with_auth(NativeProtocol::Vertex,"https://us-central1-aiplatform.googleapis.com/v1/projects/p/locations/us-central1/publishers/google",adc.clone()).is_ok());
    assert!(NativeProvider::with_auth(
        NativeProtocol::Vertex,
        "https://aiplatform.googleapis.com/v1/projects/p/locations/global/publishers/google",
        adc
    )
    .is_ok());
}
