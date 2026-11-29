#![cfg(feature = "native-credentials")]
//! Owned loopback identity services. Real cloud account compatibility is separate.
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use ring::{hmac, rand::SystemRandom, signature};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use taskloom::{
    native_providers::{
        auth::{
            AwsSource, EntraCredential, GoogleImpersonation, NativeAuthConfig, SubjectTokenSource,
            TokenFileFormat,
        },
        NativeProtocol, NativeProvider,
    },
    ChatRequest, Provider,
};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Clone)]
struct Seen {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}
type Observation = Arc<Mutex<Vec<Seen>>>;
async fn server(
    replies: Vec<(u16, &'static str, Vec<u8>)>,
) -> (String, Observation, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let observed = Arc::new(Mutex::new(Vec::new()));
    let saved = observed.clone();
    let task = tokio::spawn(async move {
        for (status, mime, body) in replies {
            let (mut socket, _) = tokio::time::timeout(Duration::from_secs(10), listener.accept())
                .await
                .unwrap()
                .unwrap();
            let mut bytes = Vec::new();
            let end = loop {
                let mut b = [0; 4096];
                let n = socket.read(&mut b).await.unwrap();
                assert!(n > 0);
                bytes.extend_from_slice(&b[..n]);
                if let Some(at) = bytes.windows(4).position(|v| v == b"\r\n\r\n") {
                    break at + 4;
                }
                assert!(bytes.len() < 65536);
            };
            let text = std::str::from_utf8(&bytes[..end]).unwrap();
            let mut first = text.lines().next().unwrap().split_whitespace();
            let method = first.next().unwrap().to_owned();
            let path = first.next().unwrap().to_owned();
            let headers = text
                .lines()
                .skip(1)
                .filter_map(|l| l.split_once(':'))
                .map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_owned()))
                .collect::<BTreeMap<_, _>>();
            let n = headers
                .get("content-length")
                .map(|v| v.parse::<usize>().unwrap())
                .unwrap_or(0);
            while bytes.len() < end + n {
                let mut b = [0; 4096];
                let n = socket.read(&mut b).await.unwrap();
                assert!(n > 0);
                bytes.extend_from_slice(&b[..n]);
            }
            saved.lock().unwrap().push(Seen {
                method,
                path,
                headers,
                body: bytes[end..end + n].to_vec(),
            });
            socket.write_all(format!("HTTP/1.1 {status} Fixture\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",body.len()).as_bytes()).await.unwrap();
            socket.write_all(&body).await.unwrap();
        }
    });
    (endpoint, observed, task)
}
fn response(value: Value) -> (u16, &'static str, Vec<u8>) {
    (200, "application/json", serde_json::to_vec(&value).unwrap())
}
fn future(seconds: i64) -> String {
    (OffsetDateTime::now_utc() + time::Duration::seconds(seconds))
        .format(&Rfc3339)
        .unwrap()
}
fn form(body: &[u8]) -> BTreeMap<String, String> {
    reqwest::Url::parse(&format!(
        "http://localhost/?{}",
        std::str::from_utf8(body).unwrap()
    ))
    .unwrap()
    .query_pairs()
    .map(|(k, v)| (k.into_owned(), v.into_owned()))
    .collect()
}
fn role_xml(access: &str, account: &str) -> Vec<u8> {
    format!("<AssumeRoleResponse><AssumeRoleResult><Credentials><AccessKeyId>{access}</AccessKeyId><SecretAccessKey>session-secret</SecretAccessKey><SessionToken>session-token</SessionToken><Expiration>{}</Expiration></Credentials><AssumedRoleUser><Arn>arn:aws:sts::{account}:assumed-role/Writer/taskloom-test</Arn></AssumedRoleUser></AssumeRoleResult></AssumeRoleResponse>",future(3600)).into_bytes()
}
fn role_config(path: std::path::PathBuf, endpoint: String) -> NativeAuthConfig {
    NativeAuthConfig::AwsAssumeRole {
        region: "us-east-1".into(),
        role_arn: "arn:aws:iam::123456789012:role/team/Writer".into(),
        session_name: "taskloom-test".into(),
        source: AwsSource::SharedFile {
            path,
            profile: "reviewed".into(),
        },
        external_id_env: None,
        sts_endpoint: Some(endpoint),
    }
}
fn subject(issuer: &str, audience: &str, sub: &str) -> String {
    let fixture: Value =
        serde_json::from_str(include_str!("data/native-adc-test-rsa.json")).unwrap();
    let pem = fixture["private_key_pem"].as_str().unwrap();
    let data = pem
        .trim()
        .strip_prefix("-----BEGIN PRIVATE KEY-----")
        .unwrap()
        .strip_suffix("-----END PRIVATE KEY-----")
        .unwrap()
        .chars()
        .filter(|v| !v.is_whitespace())
        .collect::<String>();
    let der = STANDARD.decode(data).unwrap();
    let key = signature::RsaKeyPair::from_pkcs8(&der).unwrap();
    let claims = json!({"iss":issuer,"aud":audience,"sub":sub,"exp":OffsetDateTime::now_utc().unix_timestamp()+3600});
    let input = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256","typ":"JWT"}"#),
        URL_SAFE_NO_PAD.encode(claims.to_string())
    );
    let mut signed = vec![0; key.public().modulus_len()];
    key.sign(
        &signature::RSA_PKCS1_SHA256,
        &SystemRandom::new(),
        input.as_bytes(),
        &mut signed,
    )
    .unwrap();
    format!("{input}.{}", URL_SAFE_NO_PAD.encode(signed))
}
fn verify_subject(token: &str) {
    let fixture: Value =
        serde_json::from_str(include_str!("data/native-adc-test-rsa.json")).unwrap();
    let (input, signed) = token.rsplit_once('.').unwrap();
    signature::UnparsedPublicKey::new(
        &signature::RSA_PKCS1_2048_8192_SHA256,
        STANDARD
            .decode(fixture["public_key_der_base64"].as_str().unwrap())
            .unwrap(),
    )
    .verify(input.as_bytes(), &URL_SAFE_NO_PAD.decode(signed).unwrap())
    .unwrap();
}
fn google_config(
    path: std::path::PathBuf,
    endpoint: String,
    impersonation: Option<GoogleImpersonation>,
) -> NativeAuthConfig {
    NativeAuthConfig::GoogleExternalAccount{audience:"//iam.googleapis.com/projects/123456789/locations/global/workloadIdentityPools/pool/providers/provider".into(),subject_issuer:"https://issuer.example.invalid".into(),subject_audience:"taskloom-workload".into(),subject_token_source:SubjectTokenSource::File{path,format:TokenFileFormat::Text},token_endpoint:Some(endpoint),impersonation}
}
fn azure_config(path: std::path::PathBuf, endpoint: String) -> NativeAuthConfig {
    NativeAuthConfig::AzureEntra {
        tenant_id: "11111111-2222-3333-4444-555555555555".into(),
        client_id: "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".into(),
        resource_host: "reviewed.openai.azure.com".into(),
        credential: EntraCredential::FederatedAssertion {
            source: SubjectTokenSource::File {
                path,
                format: TokenFileFormat::Text,
            },
            issuer: "https://issuer.example.invalid".into(),
            audience: "api://AzureADTokenExchange".into(),
        },
        token_endpoint: Some(endpoint),
    }
}
fn mac(key: &[u8], data: &[u8]) -> Vec<u8> {
    hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), data)
        .as_ref()
        .to_vec()
}
fn verify_sts_signature(seen: &Seen) {
    let timestamp = &seen.headers["x-amz-date"];
    let day = &timestamp[..8];
    let names = "content-type;host;x-amz-content-sha256;x-amz-date";
    let headers = names
        .split(';')
        .map(|name| format!("{name}:{}\n", seen.headers[name]))
        .collect::<String>();
    let hash = hex::encode(Sha256::digest(&seen.body));
    assert_eq!(seen.headers["x-amz-content-sha256"], hash);
    let canonical = format!("POST\n/\n\n{headers}\n{names}\n{hash}");
    let input = format!(
        "AWS4-HMAC-SHA256\n{timestamp}\n{day}/us-east-1/sts/aws4_request\n{}",
        hex::encode(Sha256::digest(canonical.as_bytes()))
    );
    let key = mac(b"AWS4source-secret", day.as_bytes());
    let key = mac(&key, b"us-east-1");
    let key = mac(&key, b"sts");
    let key = mac(&key, b"aws4_request");
    assert!(seen.headers["authorization"].ends_with(&format!(
        "Signature={}",
        hex::encode(mac(&key, input.as_bytes()))
    )));
}

#[tokio::test]
async fn sts_exact_role_signed_exchange_cached_then_source_rotation_refreshes() {
    let (endpoint, seen, server) = server(vec![
        (200, "text/xml", role_xml("ASIAFIRST", "123456789012")),
        (200, "text/xml", role_xml("ASIASECOND", "123456789012")),
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("aws");
    std::fs::write(
        &path,
        "[reviewed]\naws_access_key_id=SOURCE\naws_secret_access_key=source-secret\n",
    )
    .unwrap();
    let auth = role_config(path.clone(), endpoint).build().unwrap();
    let target =
        reqwest::Url::parse("https://bedrock-runtime.us-east-1.amazonaws.com/model/m/converse")
            .unwrap();
    for _ in 0..2 {
        assert!(auth
            .headers(NativeProtocol::Bedrock, &target, b"{}")
            .await
            .unwrap()["authorization"]
            .to_str()
            .unwrap()
            .contains("Credential=ASIAFIRST/"));
    }
    assert_eq!(seen.lock().unwrap().len(), 1);
    std::fs::write(
        path,
        "[reviewed]\naws_access_key_id=SOURCE-ROTATED\naws_secret_access_key=source-secret\n",
    )
    .unwrap();
    assert!(auth
        .headers(NativeProtocol::Bedrock, &target, b"{}")
        .await
        .unwrap()["authorization"]
        .to_str()
        .unwrap()
        .contains("Credential=ASIASECOND/"));
    server.await.unwrap();
    for request in seen.lock().unwrap().iter() {
        let form = form(&request.body);
        assert_eq!(
            form["RoleArn"],
            "arn:aws:iam::123456789012:role/team/Writer"
        );
        assert_eq!(form["RoleSessionName"], "taskloom-test");
        assert_eq!(form["Action"], "AssumeRole");
        verify_sts_signature(request);
    }
}

#[tokio::test]
async fn sts_wrong_returned_account_and_xml_entities_are_rejected() {
    for body in [
        role_xml("ASIAWRONG", "000000000000"),
        b"<!DOCTYPE x [<!ENTITY secret SYSTEM 'file:///secret'>]><x/>".to_vec(),
    ] {
        let (endpoint, _, server) = server(vec![(200, "text/xml", body)]).await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("aws");
        std::fs::write(
            &path,
            "[reviewed]\naws_access_key_id=SOURCE\naws_secret_access_key=source-secret\n",
        )
        .unwrap();
        let error = role_config(path, endpoint)
            .build()
            .unwrap()
            .headers(
                NativeProtocol::Bedrock,
                &reqwest::Url::parse("https://bedrock-runtime.us-east-1.amazonaws.com").unwrap(),
                b"{}",
            )
            .await
            .unwrap_err();
        assert!(!error.to_string().contains("source-secret"));
        server.await.unwrap();
    }
}

#[tokio::test]
async fn sso_refreshes_expired_login_and_binds_portal_account_role() {
    let (oidc, oidc_seen, oidc_server) = server(vec![response(
        json!({"accessToken":"refreshed-sso","refreshToken":"rotated-refresh","expiresIn":3600}),
    )])
    .await;
    let (portal,portal_seen,portal_server)=server(vec![response(json!({"roleCredentials":{"accessKeyId":"SSOKEY","secretAccessKey":"sso-secret","sessionToken":"sso-session","expiration":(OffsetDateTime::now_utc().unix_timestamp()+3600)*1000}}))]).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sso.json");
    std::fs::write(&path,json!({"startUrl":"https://reviewed.awsapps.com/start","region":"us-east-1","accessToken":"expired-sso","expiresAt":future(-120),"refreshToken":"old-refresh","clientId":"fixture-client","clientSecret":"fixture-secret","registrationExpiresAt":future(7200)}).to_string()).unwrap();
    let config = NativeAuthConfig::AwsSso {
        region: "us-east-1".into(),
        sso_region: "us-east-1".into(),
        account_id: "123456789012".into(),
        role_name: "ReviewedRole".into(),
        start_url: "https://reviewed.awsapps.com/start".into(),
        token_file: path,
        portal_endpoint: Some(format!("{portal}/federation/credentials")),
        oidc_endpoint: Some(format!("{oidc}/token")),
    };
    let auth = config.build().unwrap();
    let url = reqwest::Url::parse("https://bedrock-runtime.us-east-1.amazonaws.com").unwrap();
    let (a, b) = tokio::join!(
        auth.headers(NativeProtocol::Bedrock, &url, b"{}"),
        auth.headers(NativeProtocol::Bedrock, &url, b"{}")
    );
    for headers in [a.unwrap(), b.unwrap()] {
        assert!(headers["authorization"]
            .to_str()
            .unwrap()
            .contains("Credential=SSOKEY/"));
        assert_eq!(headers["x-amz-security-token"], "sso-session");
    }
    oidc_server.await.unwrap();
    portal_server.await.unwrap();
    let oidc = oidc_seen.lock().unwrap();
    let body: Value = serde_json::from_slice(&oidc[0].body).unwrap();
    assert_eq!(body["grantType"], "refresh_token");
    assert_eq!(body["refreshToken"], "old-refresh");
    let portal = portal_seen.lock().unwrap();
    assert_eq!(portal[0].method, "GET");
    assert_eq!(portal[0].headers["x-amz-sso_bearer_token"], "refreshed-sso");
    assert_eq!(
        portal[0].path,
        "/federation/credentials?account_id=123456789012&role_name=ReviewedRole"
    );
    assert_eq!(portal.len(), 1);
}

#[tokio::test]
async fn workload_exchange_and_exact_service_account_impersonation_use_signed_subject() {
    let (sts,sts_seen,sts_server)=server(vec![response(json!({"access_token":"sts-access","token_type":"Bearer","expires_in":3600,"issued_token_type":"urn:ietf:params:oauth:token-type:access_token"}))]).await;
    let (iam, iam_seen, iam_server) = server(vec![response(
        json!({"accessToken":"impersonated-access","expireTime":future(3600)}),
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("subject.jwt");
    std::fs::write(
        &path,
        subject(
            "https://issuer.example.invalid",
            "taskloom-workload",
            "workload-1",
        ),
    )
    .unwrap();
    let auth=google_config(path,format!("{sts}/v1/token"),Some(GoogleImpersonation{service_account:"reviewed@project.iam.gserviceaccount.com".into(),endpoint:Some(format!("{iam}/v1/projects/-/serviceAccounts/reviewed@project.iam.gserviceaccount.com:generateAccessToken"))})).build().unwrap();
    let target=reqwest::Url::parse("https://us-central1-aiplatform.googleapis.com/v1/projects/p/locations/us-central1/publishers/google").unwrap();
    for _ in 0..2 {
        assert_eq!(
            auth.headers(NativeProtocol::Vertex, &target, b"{}")
                .await
                .unwrap()["authorization"],
            "Bearer impersonated-access"
        );
    }
    sts_server.await.unwrap();
    iam_server.await.unwrap();
    let sts = sts_seen.lock().unwrap();
    let fields = form(&sts[0].body);
    assert_eq!(fields["audience"],"//iam.googleapis.com/projects/123456789/locations/global/workloadIdentityPools/pool/providers/provider");
    verify_subject(&fields["subject_token"]);
    assert_eq!(
        fields["subject_token_type"],
        "urn:ietf:params:oauth:token-type:jwt"
    );
    let iam = iam_seen.lock().unwrap();
    assert_eq!(iam[0].headers["authorization"], "Bearer sts-access");
    assert_eq!(iam[0].path,"/v1/projects/-/serviceAccounts/reviewed@project.iam.gserviceaccount.com:generateAccessToken");
    assert_eq!(iam.len(), 1);
}

#[tokio::test]
async fn workload_source_rotation_reexchanges_and_wrong_issuer_never_dispatches() {
    let (endpoint, seen, server) = server(vec![
        response(json!({"access_token":"token-first","token_type":"Bearer","expires_in":3600})),
        response(json!({"access_token":"token-second","token_type":"Bearer","expires_in":3600})),
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("subject.jwt");
    std::fs::write(
        &path,
        subject(
            "https://issuer.example.invalid",
            "taskloom-workload",
            "first",
        ),
    )
    .unwrap();
    let auth = google_config(path.clone(), endpoint, None).build().unwrap();
    let url = reqwest::Url::parse("https://aiplatform.googleapis.com/v1").unwrap();
    assert_eq!(
        auth.headers(NativeProtocol::Vertex, &url, b"{}")
            .await
            .unwrap()["authorization"],
        "Bearer token-first"
    );
    std::fs::write(
        &path,
        subject(
            "https://issuer.example.invalid",
            "taskloom-workload",
            "second",
        ),
    )
    .unwrap();
    assert_eq!(
        auth.headers(NativeProtocol::Vertex, &url, b"{}")
            .await
            .unwrap()["authorization"],
        "Bearer token-second"
    );
    std::fs::write(
        &path,
        subject("https://wrong-issuer.invalid", "taskloom-workload", "wrong"),
    )
    .unwrap();
    assert!(auth
        .headers(NativeProtocol::Vertex, &url, b"{}")
        .await
        .is_err());
    server.await.unwrap();
    assert_eq!(seen.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn entra_federated_refresh_is_cached_and_azure_generation_uses_bearer() {
    let (tokens, token_seen, token_server) = server(vec![
        response(json!({"access_token":"entra-first","token_type":"Bearer","expires_in":3600})),
        response(json!({"access_token":"entra-second","token_type":"Bearer","expires_in":3600})),
    ])
    .await;
    let completion = json!({"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"ok"}}],"usage":{"prompt_tokens":2,"completion_tokens":1}});
    let (model, model_seen, model_server) = server(vec![
        response(completion.clone()),
        response(completion.clone()),
        response(completion),
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("assertion.jwt");
    std::fs::write(
        &path,
        subject(
            "https://issuer.example.invalid",
            "api://AzureADTokenExchange",
            "first",
        ),
    )
    .unwrap();
    let auth = azure_config(path.clone(), format!("{tokens}/tenant/token"))
        .build()
        .unwrap();
    let provider = NativeProvider::with_auth(
        NativeProtocol::Azure,
        format!("{model}/openai/deployments/demo/chat/completions?api-version=2024-10-21"),
        auth,
    )
    .unwrap();
    let request = ChatRequest {
        model: "demo".into(),
        system_prompt: "host".into(),
        user_prompt: "hello".into(),
        images: vec![],
        temperature: 0.0,
        max_output_tokens: Some(32),
        json: false,
        schema: None,
        schema_name: "test".into(),
        seed: None,
    };
    for _ in 0..2 {
        assert_eq!(
            provider.complete(&request, None).await.unwrap().content,
            "ok"
        );
    }
    std::fs::write(
        path,
        subject(
            "https://issuer.example.invalid",
            "api://AzureADTokenExchange",
            "second",
        ),
    )
    .unwrap();
    provider.complete(&request, None).await.unwrap();
    token_server.await.unwrap();
    model_server.await.unwrap();
    let tokens = token_seen.lock().unwrap();
    assert_eq!(tokens.len(), 2);
    let body = form(&tokens[0].body);
    assert_eq!(body["grant_type"], "client_credentials");
    assert_eq!(
        body["scope"],
        "https://cognitiveservices.azure.com/.default"
    );
    assert_eq!(
        body["client_assertion_type"],
        "urn:ietf:params:oauth:client-assertion-type:jwt-bearer"
    );
    verify_subject(&body["client_assertion"]);
    let models = model_seen.lock().unwrap();
    assert_eq!(models[0].headers["authorization"], "Bearer entra-first");
    assert_eq!(models[1].headers["authorization"], "Bearer entra-first");
    assert_eq!(models[2].headers["authorization"], "Bearer entra-second");
    assert!(models.iter().all(|v| !v.headers.contains_key("api-key")));
}

#[test]
fn identity_sources_reject_unapproved_endpoints_and_change_frozen_identity() {
    let path = std::path::PathBuf::from("explicit-subject");
    let mut config = google_config(path.clone(), "https://evil.invalid/token".into(), None);
    assert!(config.build().is_err());
    if let NativeAuthConfig::GoogleExternalAccount { token_endpoint, .. } = &mut config {
        *token_endpoint = None;
    }
    let first = config.build().unwrap();
    if let NativeAuthConfig::GoogleExternalAccount {
        subject_audience, ..
    } = &mut config
    {
        *subject_audience = "other-workload".into();
    }
    assert_ne!(first.identity(), config.build().unwrap().identity());
    let mut azure = azure_config(
        path,
        "https://login.microsoftonline.com/other-tenant/oauth2/v2.0/token".into(),
    );
    assert!(azure.build().is_err());
    if let NativeAuthConfig::AzureEntra { token_endpoint, .. } = &mut azure {
        *token_endpoint = None;
    }
    let auth = azure.build().unwrap();
    assert!(NativeProvider::with_auth(NativeProtocol::Azure,"https://unreviewed.openai.azure.com/openai/deployments/demo/chat/completions?api-version=2024-10-21",auth).is_err());
}

#[tokio::test]
async fn failed_identity_exchange_redacts_body_and_does_not_fallback() {
    let (endpoint, seen, server) = server(vec![(
        401,
        "application/json",
        br#"{"error":"private-subject-secret"}"#.to_vec(),
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("jwt");
    std::fs::write(
        &path,
        subject(
            "https://issuer.example.invalid",
            "taskloom-workload",
            "test",
        ),
    )
    .unwrap();
    let auth = google_config(path, endpoint, None).build().unwrap();
    let error = auth
        .headers(
            NativeProtocol::Vertex,
            &reqwest::Url::parse("https://aiplatform.googleapis.com/v1").unwrap(),
            b"{}",
        )
        .await
        .unwrap_err();
    assert_eq!(error.kind(), "auth");
    assert!(!error.to_string().contains("private-subject-secret"));
    server.await.unwrap();
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn standard_external_account_adc_import_uses_exact_json_subject_field() {
    let (endpoint, seen, server) = server(vec![response(
        json!({"access_token":"adc-exchanged","token_type":"Bearer","expires_in":3600}),
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("subject.json");
    std::fs::write(&source,json!({"selected_token":subject("https://issuer.example.invalid","taskloom-workload","selected"),"other_token":"must-not-select"}).to_string()).unwrap();
    let adc = dir.path().join("external.json");
    let mut document = json!({"type":"external_account","audience":"//iam.googleapis.com/projects/123456789/locations/global/workloadIdentityPools/pool/providers/provider","subject_token_type":"urn:ietf:params:oauth:token-type:jwt","token_url":format!("{endpoint}/v1/token"),"credential_source":{"file":source,"format":{"type":"json","subject_token_field_name":"selected_token"}}});
    std::fs::write(&adc, document.to_string()).unwrap();
    let config = NativeAuthConfig::google_external_account_from_adc(
        &adc,
        "https://issuer.example.invalid",
        "taskloom-workload",
    )
    .unwrap();
    let headers = config
        .build()
        .unwrap()
        .headers(
            NativeProtocol::Vertex,
            &reqwest::Url::parse("https://aiplatform.googleapis.com/v1").unwrap(),
            b"{}",
        )
        .await
        .unwrap();
    assert_eq!(headers["authorization"], "Bearer adc-exchanged");
    server.await.unwrap();
    let seen = seen.lock().unwrap();
    verify_subject(&form(&seen[0].body)["subject_token"]);
    document["credential_source"]["url"] = json!("http://169.254.169.254/token");
    std::fs::write(&adc, document.to_string()).unwrap();
    assert!(NativeAuthConfig::google_external_account_from_adc(
        &adc,
        "https://issuer.example.invalid",
        "taskloom-workload"
    )
    .is_err());
}

#[tokio::test]
async fn entra_client_secret_is_explicit_and_near_expiry_token_is_reacquired() {
    struct EnvGuard(String);
    impl Drop for EnvGuard {
        fn drop(&mut self) {
            std::env::remove_var(&self.0);
        }
    }
    let variable = format!("TASKLOOM_FIXTURE_ENTRA_SECRET_{}", std::process::id());
    std::env::set_var(&variable, "explicit-client-secret");
    let _guard = EnvGuard(variable.clone());
    let (endpoint, seen, server) = server(vec![
        response(json!({"access_token":"near-expiry","token_type":"Bearer","expires_in":61})),
        response(json!({"access_token":"fresh-access","token_type":"Bearer","expires_in":3600})),
    ])
    .await;
    let config = NativeAuthConfig::AzureEntra {
        tenant_id: "11111111-2222-3333-4444-555555555555".into(),
        client_id: "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".into(),
        resource_host: "reviewed.openai.azure.com".into(),
        credential: EntraCredential::ClientSecretEnvironment { variable },
        token_endpoint: Some(endpoint),
    };
    let auth = config.build().unwrap();
    let target=reqwest::Url::parse("https://reviewed.openai.azure.com/openai/deployments/demo/chat/completions?api-version=2024-10-21").unwrap();
    assert_eq!(
        auth.headers(NativeProtocol::Azure, &target, b"{}")
            .await
            .unwrap()["authorization"],
        "Bearer near-expiry"
    );
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(
        auth.headers(NativeProtocol::Azure, &target, b"{}")
            .await
            .unwrap()["authorization"],
        "Bearer fresh-access"
    );
    server.await.unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    for request in seen.iter() {
        let fields = form(&request.body);
        assert_eq!(fields["client_secret"], "explicit-client-secret");
        assert!(!fields.contains_key("client_assertion"));
    }
}

#[tokio::test]
async fn sso_mismatched_login_and_expired_registration_never_contact_identity_service() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/token", listener.local_addr().unwrap());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sso.json");
    for wrong_start in [true, false] {
        std::fs::write(&path,json!({"startUrl":if wrong_start{"https://wrong.awsapps.com/start"}else{"https://reviewed.awsapps.com/start"},"region":"us-east-1","accessToken":"expired","expiresAt":future(-120),"refreshToken":"refresh","clientId":"client","clientSecret":"secret","registrationExpiresAt":future(-120)}).to_string()).unwrap();
        let config = NativeAuthConfig::AwsSso {
            region: "us-east-1".into(),
            sso_region: "us-east-1".into(),
            account_id: "123456789012".into(),
            role_name: "ReviewedRole".into(),
            start_url: "https://reviewed.awsapps.com/start".into(),
            token_file: path.clone(),
            portal_endpoint: Some(endpoint.clone()),
            oidc_endpoint: Some(endpoint.clone()),
        };
        assert!(config
            .build()
            .unwrap()
            .headers(
                NativeProtocol::Bedrock,
                &reqwest::Url::parse("https://bedrock-runtime.us-east-1.amazonaws.com").unwrap(),
                b"{}"
            )
            .await
            .is_err());
    }

    assert!(
        tokio::time::timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err()
    );
}

#[test]
fn environment_inventory_is_explicit_and_recurses_into_selected_sources() {
    let role = NativeAuthConfig::AwsAssumeRole {
        region: "us-east-1".into(),
        role_arn: "arn:aws:iam::123456789012:role/Writer".into(),
        session_name: "reviewed".into(),
        source: AwsSource::Environment,
        external_id_env: Some("REVIEWED_EXTERNAL_ID".into()),
        sts_endpoint: None,
    };
    assert_eq!(
        role.environment_names(),
        [
            "AWS_ACCESS_KEY_ID",
            "AWS_SECRET_ACCESS_KEY",
            "AWS_SESSION_TOKEN",
            "REVIEWED_EXTERNAL_ID"
        ]
        .map(str::to_owned)
        .into_iter()
        .collect()
    );
    let mut external = google_config(
        "unused".into(),
        "https://sts.googleapis.com/v1/token".into(),
        None,
    );
    if let NativeAuthConfig::GoogleExternalAccount {
        subject_token_source,
        ..
    } = &mut external
    {
        *subject_token_source = SubjectTokenSource::Environment {
            variable: "REVIEWED_SUBJECT".into(),
        };
    }
    assert_eq!(
        external.environment_names(),
        ["REVIEWED_SUBJECT".to_owned()].into_iter().collect()
    );
    let mut azure = azure_config("unused".into(), "http://127.0.0.1/token".into());
    if let NativeAuthConfig::AzureEntra { credential, .. } = &mut azure {
        *credential = EntraCredential::ClientSecretEnvironment {
            variable: "REVIEWED_SECRET".into(),
        };
    }
    assert_eq!(
        azure.environment_names(),
        ["REVIEWED_SECRET".to_owned()].into_iter().collect()
    );
    assert_eq!(
        NativeAuthConfig::VertexAdcEnvironment.environment_names(),
        ["GOOGLE_APPLICATION_CREDENTIALS".to_owned()]
            .into_iter()
            .collect()
    );
    assert!(NativeAuthConfig::VertexAdc {
        path: "explicit-never-read".into()
    }
    .environment_names()
    .is_empty());
}

#[tokio::test]
async fn missing_explicit_sources_never_fallback_or_contact_identity_service() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/token", listener.local_addr().unwrap());
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("explicit-missing-source");
    let configs=[
        (role_config(missing.clone(),endpoint.clone()),NativeProtocol::Bedrock,"https://bedrock-runtime.us-east-1.amazonaws.com"),
        (google_config(missing.clone(),endpoint.clone(),None),NativeProtocol::Vertex,"https://aiplatform.googleapis.com/v1"),
        (azure_config(missing,endpoint),NativeProtocol::Azure,"https://reviewed.openai.azure.com/openai/deployments/demo/chat/completions?api-version=2024-10-21"),
    ];
    for (config, protocol, target) in configs {
        let auth = config.build().unwrap();
        assert!(auth
            .headers(protocol, &reqwest::Url::parse(target).unwrap(), b"{}")
            .await
            .is_err());
    }
    assert!(
        tokio::time::timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err()
    );
}
