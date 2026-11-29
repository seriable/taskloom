#![cfg(all(feature = "app", feature = "oidc"))]
//! Local real HTTP/SQL acceptance. Optional PG URL must name a disposable,
//! caller-owned, already-created database. No production IdP is contacted.
use axum::{
    extract::{Query, Request, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use base64::Engine;
use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::Row;
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use taskloom::runtime::{
    app::{
        login::{self, BrowserLogin, BrowserLoginConfig, SharedBrowserLoginConfig},
        oidc::*,
    },
    database::*,
};
use tokio::sync::Notify;

const DER:&str="302e020100300506032b657004220420999831564440061f00c105309cafd09a83b7f2a14eb8bd6f277cf3e395a6a8ba";
const ROTATED_DER:&str="302e020100300506032b657004220420983e64431c2c578b689f28a1f33460c269f141882506cd9ba69b69c100d07c1b";
fn jwks(rotated: bool) -> Value {
    json!({"keys":[{"kid":if rotated{"new"}else{"fixture"},"alg":"EdDSA","use":"sig","kty":"OKP","crv":"Ed25519","x":if rotated{"Xr9hMswBDO9fFkongt7IpoIigOrcNZP7fAf-_pyJw1w"}else{"X9uGsHHaYVpjr4h1NEQDlfZyatiKvhoB6svb3hbTnlg"}}]})
}
fn policy() -> OidcPolicy {
    OidcPolicy {
        issuer: "https://idp-fixture.invalid/issuer".into(),
        audience: "browser-client".into(),
        algorithm: OidcAlgorithm::EdDSA,
        jwks: jwks(false),
        bindings: vec![OidcSubjectBinding {
            issuer: "https://idp-fixture.invalid/issuer".into(),
            subject: "external-alice".into(),
            user: "alice".into(),
        }],
        revoked_jti: Default::default(),
        max_token_lifetime_seconds: 600,
    }
}
#[derive(Default)]
struct Idp {
    codes: Mutex<BTreeMap<String, BTreeMap<String, String>>>,
    verifiers: Mutex<Vec<String>>,
    refresh: Mutex<BTreeMap<String, String>>,
    attempts: AtomicUsize,
    refreshes: AtomicUsize,
    mode: AtomicUsize,
    entered: Notify,
    resume: Notify,
}
async fn authorize(
    State(idp): State<Arc<Idp>>,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    assert_eq!(query["scope"], "openid offline_access");
    assert_eq!(query["code_challenge_method"], "S256");
    let code = uuid::Uuid::new_v4().simple().to_string();
    let mut redirect = reqwest::Url::parse(&query["redirect_uri"]).unwrap();
    redirect
        .query_pairs_mut()
        .append_pair("state", &query["state"])
        .append_pair("code", &code);
    idp.codes.lock().unwrap().insert(code, query);
    (
        StatusCode::SEE_OTHER,
        [(header::LOCATION, redirect.to_string())],
    )
        .into_response()
}
async fn exchange(State(idp): State<Arc<Idp>>, request: Request) -> Response {
    idp.attempts.fetch_add(1, Ordering::SeqCst);
    let raw = axum::body::to_bytes(request.into_body(), 16384)
        .await
        .unwrap();
    let url = reqwest::Url::parse(&format!(
        "https://form.invalid/?{}",
        std::str::from_utf8(&raw).unwrap()
    ))
    .unwrap();
    let form = url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect::<BTreeMap<_, _>>();
    assert_eq!(form["client_id"], "browser-client");
    let refresh = form["grant_type"] == "refresh_token";
    let nonce = if refresh {
        idp.refreshes.fetch_add(1, Ordering::SeqCst);
        let Some(nonce) = idp.refresh.lock().unwrap().remove(&form["refresh_token"]) else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        nonce
    } else {
        assert_eq!(form["grant_type"], "authorization_code");
        let Some(query) = idp.codes.lock().unwrap().remove(&form["code"]) else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        assert_eq!(query["redirect_uri"], form["redirect_uri"]);
        idp.verifiers
            .lock()
            .unwrap()
            .push(form["code_verifier"].clone());
        assert_eq!(
            query["code_challenge"],
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(Sha256::digest(form["code_verifier"].as_bytes()))
        );
        query["nonce"].clone()
    };
    let mode = idp.mode.load(Ordering::SeqCst);
    if mode == 1 {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    if mode == 4 {
        idp.entered.notify_one();
        idp.resume.notified().await;
    }
    let now = jsonwebtoken::get_current_timestamp();
    let mut claims = json!({"iss":"https://idp-fixture.invalid/issuer","sub":if mode==2{"external-impostor"}else{"external-alice"},"aud":"browser-client","iat":now,"exp":if mode==7{now+1}else{now+300},"jti":uuid::Uuid::new_v4().to_string()});
    // Refresh may omit nonce; code exchange may never omit it.
    if !refresh || mode == 5 {
        claims["nonce"] = json!(if mode == 5 { "wrong-nonce" } else { &nonce });
    }
    let rotated = mode == 6;
    let mut header = Header::new(Algorithm::EdDSA);
    header.kid = Some(if rotated { "new" } else { "fixture" }.into());
    let token = encode(
        &header,
        &claims,
        &EncodingKey::from_ed_der(&hex::decode(if rotated { ROTATED_DER } else { DER }).unwrap()),
    )
    .unwrap();
    let replacement = format!("private-refresh-{}", uuid::Uuid::new_v4());
    idp.refresh
        .lock()
        .unwrap()
        .insert(replacement.clone(), nonce);
    Json(json!({"id_token":token,"refresh_token":replacement,"access_token":"never-persist-provider-access"})).into_response()
}
async fn probe(State(store): State<SqlIdentityStore>, request: Request) -> Response {
    let token = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|s| s.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .unwrap_or("");
    let result = async {
        let actor = store.authenticate(token).await?;
        store
            .authorize(
                &actor,
                &DatabaseNamespace::new("tenant", "project")?,
                ProjectPermission::Read,
            )
            .await
    }
    .await;
    match result {
        Ok(_) => StatusCode::OK,
        Err(_) => StatusCode::UNAUTHORIZED,
    }
    .into_response()
}
struct Harness {
    _dir: tempfile::TempDir,
    db: SqlDatabase,
    second_db: SqlDatabase,
    url: String,
    config: BrowserLoginConfig,
    shared: SharedBrowserLoginConfig,
    logins: Vec<Arc<BrowserLogin>>,
    bases: Vec<String>,
    servers: Vec<tokio::task::JoinHandle<()>>,
    idp: Arc<Idp>,
    client: reqwest::Client,
}
impl Harness {
    async fn new(pg: Option<String>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let url =
            pg.unwrap_or_else(|| SqlDatabase::sqlite_url(dir.path().join("login.sqlite")).unwrap());
        let db = SqlDatabase::connect(&url, DatabaseOptions::default())
            .await
            .unwrap();
        db.migrate().await.unwrap();
        db.identities()
            .put_user(
                ServiceUser {
                    id: "alice".into(),
                    enabled: true,
                    memberships: vec![ProjectMembership {
                        tenant: "tenant".into(),
                        project: "project".into(),
                        role: ProjectRole::Reader,
                    }],
                },
                0,
                "fixture",
            )
            .await
            .unwrap();
        let second_db = SqlDatabase::connect(&url, DatabaseOptions::default())
            .await
            .unwrap();
        let idp = Arc::new(Idp::default());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let idp_base = format!("http://{}", listener.local_addr().unwrap());
        let router = Router::new()
            .route("/authorize", get(authorize))
            .route("/token", post(exchange))
            .with_state(idp.clone());
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let config = BrowserLoginConfig {
            authorization_endpoint: format!("{idp_base}/authorize"),
            token_endpoint: format!("{idp_base}/token"),
            client_id: "browser-client".into(),
            client_secret_env: None,
            redirect_uri: format!("{base}/auth/callback"),
            success_path: "/console".into(),
            pending_ttl_seconds: 60,
            session_ttl_seconds: 600,
            max_pending: 20,
            max_sessions: 20,
            allow_http_loopback_for_tests: true,
        };
        let env = format!("TASKLOOM_TEST_BROWSER_{}", uuid::Uuid::new_v4().simple());
        std::env::set_var(
            &env,
            base64::engine::general_purpose::STANDARD.encode([42; 32]),
        );
        let shared = SharedBrowserLoginConfig {
            namespace: uuid::Uuid::new_v4().simple().to_string(),
            encryption_key_env: env,
            enable_refresh: true,
        };
        let login = BrowserLogin::new_shared(
            config.clone(),
            Arc::new(OidcVerifier::new(policy()).unwrap()),
            &db,
            shared.clone(),
        )
        .await
        .unwrap();
        let router = Self::router(login.clone(), db.identities());
        let api_server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let mut host = Self {
            _dir: dir,
            db,
            second_db,
            url,
            config,
            shared,
            logins: vec![login],
            bases: vec![base],
            servers: vec![server, api_server],
            idp,
            client: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap(),
        };
        host.replica().await;
        host
    }
    fn router(login: Arc<BrowserLogin>, identities: SqlIdentityStore) -> Router {
        Router::new()
            .route("/probe", get(probe))
            .with_state(identities)
            .layer(axum::middleware::from_fn_with_state(
                login.clone(),
                login::cookie_bridge,
            ))
            .merge(login::router(login))
    }
    async fn replica(&mut self) -> usize {
        let login = BrowserLogin::new_shared(
            self.config.clone(),
            Arc::new(OidcVerifier::new(policy()).unwrap()),
            &self.second_db,
            self.shared.clone(),
        )
        .await
        .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        self.bases
            .push(format!("http://{}", listener.local_addr().unwrap()));
        let router = Self::router(login.clone(), self.second_db.identities());
        self.logins.push(login);
        self.servers.push(tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap()
        }));
        self.logins.len() - 1
    }
    async fn flow(&self) -> (String, String) {
        let response = self
            .client
            .get(format!("{}/auth/login", self.bases[0]))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 303);
        let cookie = response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let response = self
            .client
            .get(response.headers()[header::LOCATION].to_str().unwrap())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 303);
        (
            response.headers()[header::LOCATION]
                .to_str()
                .unwrap()
                .into(),
            cookie,
        )
    }
    async fn callback(&self, index: usize, url: &str, cookie: &str) -> reqwest::Response {
        let path = reqwest::Url::parse(url).unwrap();
        self.client
            .get(format!(
                "{}{}?{}",
                self.bases[index],
                path.path(),
                path.query().unwrap()
            ))
            .header(header::COOKIE, cookie)
            .send()
            .await
            .unwrap()
    }
    async fn complete(&self) -> (String, String) {
        let (url, binding) = self.flow().await;
        let response = self.callback(1, &url, &binding).await;
        assert_eq!(response.status(), 303);
        let cookie = response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let session = self.inspect(0, &cookie).await;
        (cookie, session["csrf"].as_str().unwrap().into())
    }
    async fn inspect(&self, index: usize, cookie: &str) -> Value {
        self.client
            .get(format!("{}/auth/session", self.bases[index]))
            .header(header::COOKIE, cookie)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }
    fn refresh(
        &self,
        index: usize,
        cookie: &str,
        csrf: &str,
        generation: u64,
    ) -> reqwest::RequestBuilder {
        self.client
            .post(format!("{}/auth/refresh", self.bases[index]))
            .header(header::COOKIE, cookie)
            .header(header::ORIGIN, &self.bases[0])
            .header("x-taskloom-csrf", csrf)
            .header("x-taskloom-refresh-generation", generation)
    }
    async fn logout(&self, index: usize, cookie: &str, csrf: &str) -> reqwest::Response {
        self.client
            .post(format!("{}/auth/logout", self.bases[index]))
            .header(header::COOKIE, cookie)
            .header(header::ORIGIN, &self.bases[0])
            .header("x-taskloom-csrf", csrf)
            .send()
            .await
            .unwrap()
    }
    async fn access(&self, index: usize, cookie: &str) -> StatusCode {
        self.client
            .get(format!("{}/probe", self.bases[index]))
            .header(header::COOKIE, cookie)
            .send()
            .await
            .unwrap()
            .status()
    }
    async fn user(&self, enabled: bool, membership: bool) {
        let snapshot = self.db.identities().snapshot().await.unwrap();
        let mut user = snapshot.users["alice"].clone();
        user.enabled = enabled;
        if !membership {
            user.memberships.clear();
        }
        self.db
            .identities()
            .put_user(user, snapshot.revision, "fixture")
            .await
            .unwrap();
    }
    async fn child_probe(
        &self,
        mode: &str,
        callback: &str,
        binding: &str,
        cookie: &str,
        csrf: &str,
    ) {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args(["shared_process_child_helper", "--ignored", "--exact"])
            .env("TASKLOOM_BROWSER_CHILD_MODE", mode)
            .env("TASKLOOM_BROWSER_CHILD_URL", &self.url)
            .env(
                "TASKLOOM_BROWSER_CHILD_CONFIG",
                serde_json::to_string(&self.config).unwrap(),
            )
            .env(
                "TASKLOOM_BROWSER_CHILD_SHARED",
                serde_json::to_string(&self.shared).unwrap(),
            )
            .env("TASKLOOM_BROWSER_CHILD_CALLBACK", callback)
            .env("TASKLOOM_BROWSER_CHILD_BINDING", binding)
            .env("TASKLOOM_BROWSER_CHILD_COOKIE", cookie)
            .env("TASKLOOM_BROWSER_CHILD_CSRF", csrf);
        let output = tokio::task::spawn_blocking(move || command.output())
            .await
            .unwrap()
            .unwrap();
        assert!(
            output.status.success(),
            "fresh process failed: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    async fn close(self) {
        for login in &self.logins {
            login.shutdown().await.unwrap();
        }
        for server in self.servers {
            server.abort();
            let _ = server.await;
        }
        self.second_db.close().await;
        self.db.close().await;
        std::env::remove_var(&self.shared.encryption_key_env);
    }
}

async fn run_cross_replica_contract(mut host: Harness) {
    // Both callbacks race through separate pools. Exactly one external POST.
    let (url, binding) = host.flow().await;
    let (a, b) = tokio::join!(
        host.callback(0, &url, &binding),
        host.callback(1, &url, &binding)
    );
    assert_eq!(
        [a.status(), b.status()]
            .iter()
            .filter(|s| **s == StatusCode::SEE_OTHER)
            .count(),
        1
    );
    assert_eq!(host.idp.attempts.load(Ordering::SeqCst), 1);
    let winner = if a.status() == StatusCode::SEE_OTHER {
        a
    } else {
        b
    };
    let cookie = winner.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let csrf = host.inspect(1, &cookie).await["csrf"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(host.access(0, &cookie).await, 200);
    assert_eq!(host.access(1, &cookie).await, 200);
    // A reconstructed store reads the same encrypted session without replay.
    let third = host.replica().await;
    assert_eq!(host.access(third, &cookie).await, 200);
    host.child_probe("session", "", "", &cookie, &csrf).await;
    assert_eq!(host.idp.attempts.load(Ordering::SeqCst), 1);
    let old = host
        .db
        .identities()
        .snapshot()
        .await
        .unwrap()
        .tokens
        .values()
        .find(|t| !t.revoked)
        .unwrap()
        .id
        .clone();
    let (a, b) = tokio::join!(
        host.refresh(0, &cookie, &csrf, 1).send(),
        host.refresh(1, &cookie, &csrf, 1).send()
    );
    assert_eq!(
        [a.unwrap().status(), b.unwrap().status()]
            .iter()
            .filter(|s| **s == StatusCode::OK)
            .count(),
        1
    );
    assert_eq!(host.idp.refreshes.load(Ordering::SeqCst), 1);
    assert!(host.db.identities().snapshot().await.unwrap().tokens[&old].revoked);
    assert_eq!(host.inspect(third, &cookie).await["refresh_generation"], 2);
    assert_eq!(
        host.refresh(third, &cookie, &csrf, 1)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(host.idp.refreshes.load(Ordering::SeqCst), 1);
    // Membership is SQL authority on every request.
    host.user(true, false).await;
    assert_eq!(host.access(third, &cookie).await, 401);
    let snapshot = host.db.identities().snapshot().await.unwrap();
    let mut user = snapshot.users["alice"].clone();
    user.memberships = vec![ProjectMembership {
        tenant: "tenant".into(),
        project: "project".into(),
        role: ProjectRole::Reader,
    }];
    host.db
        .identities()
        .put_user(user, snapshot.revision, "fixture")
        .await
        .unwrap();
    assert_eq!(host.access(third, &cookie).await, 200);
    host.logins[0].shutdown().await.unwrap();
    assert_eq!(host.access(1, &cookie).await, 200);
    assert_eq!(host.logout(1, &cookie, &csrf).await.status(), 204);
    assert_eq!(host.access(third, &cookie).await, 401);
    host.close().await;
}
#[tokio::test]
async fn sqlite_shared_exchange_refresh_membership_shutdown_logout() {
    run_cross_replica_contract(Harness::new(None).await).await;
}

async fn run_unknown_contract(mut host: Harness) {
    host.idp.mode.store(1, Ordering::SeqCst);
    let (url, binding) = host.flow().await;
    assert_eq!(host.callback(1, &url, &binding).await.status(), 401);
    assert_eq!(host.idp.attempts.load(Ordering::SeqCst), 1);
    let third = host.replica().await;
    host.idp.mode.store(0, Ordering::SeqCst);
    assert_eq!(host.callback(third, &url, &binding).await.status(), 401);
    host.child_probe("exchange", &url, &binding, "", "").await;
    assert_eq!(host.idp.attempts.load(Ordering::SeqCst), 1);
    let (cookie, csrf) = host.complete().await;
    host.idp.mode.store(1, Ordering::SeqCst);
    assert_eq!(
        host.refresh(1, &cookie, &csrf, 1)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    host.idp.mode.store(0, Ordering::SeqCst);
    let fourth = host.replica().await;
    assert_eq!(
        host.refresh(fourth, &cookie, &csrf, 1)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    host.child_probe("refresh", "", "", &cookie, &csrf).await;
    assert_eq!(host.idp.refreshes.load(Ordering::SeqCst), 1);
    let session = host.inspect(fourth, &cookie).await;
    assert_eq!(session["authenticated"], false);
    assert_eq!(session["reauthentication_required"], true);
    assert_eq!(host.logout(fourth, &cookie, &csrf).await.status(), 204);
    host.close().await;
}
#[tokio::test]
async fn sqlite_unknown_exchange_and_refresh_survive_reconstruction() {
    run_unknown_contract(Harness::new(None).await).await;
}

async fn run_admin_race(host: Harness, disable: bool) {
    let (cookie, csrf) = host.complete().await;
    let old = host
        .db
        .identities()
        .snapshot()
        .await
        .unwrap()
        .tokens
        .values()
        .find(|t| !t.revoked)
        .unwrap()
        .id
        .clone();
    host.idp.mode.store(4, Ordering::SeqCst);
    let request = host.refresh(1, &cookie, &csrf, 1);
    let pending = tokio::spawn(async move { request.send().await.unwrap() });
    tokio::time::timeout(Duration::from_secs(5), host.idp.entered.notified())
        .await
        .unwrap();
    if disable {
        host.user(false, true).await;
    } else {
        host.db
            .identities()
            .revoke_token(&old, "admin")
            .await
            .unwrap();
    }
    host.idp.resume.notify_one();
    assert_eq!(pending.await.unwrap().status(), 401);
    assert_eq!(host.access(0, &cookie).await, 401);
    assert_eq!(host.idp.refreshes.load(Ordering::SeqCst), 1);
    assert_eq!(
        host.db.identities().snapshot().await.unwrap().tokens.len(),
        1,
        "revocation must not create a replacement local token"
    );
    host.close().await;
}
#[tokio::test]
async fn sqlite_admin_revoke_during_paused_refresh_cannot_revive() {
    run_admin_race(Harness::new(None).await, false).await;
}
#[tokio::test]
async fn sqlite_admin_disable_during_paused_refresh_cannot_revive() {
    run_admin_race(Harness::new(None).await, true).await;
}

async fn run_shared_keys(host: Harness) {
    let verifier = OidcVerifier::new(policy()).unwrap();
    let a = host.logins[0].shared_sessions().unwrap();
    let b = host.logins[1].shared_sessions().unwrap();
    assert_eq!(a.approve_jwks(&verifier, 0, jwks(true)).await.unwrap(), 1);
    assert!(b.approve_jwks(&verifier, 0, jwks(false)).await.is_err());
    assert_eq!(b.approved_jwks().await.unwrap().0, 1);
    let mut expanded = policy();
    expanded.bindings.push(OidcSubjectBinding {
        issuer: expanded.issuer.clone(),
        subject: "external-impostor".into(),
        user: "alice".into(),
    });
    assert!(a
        .approve_jwks(&OidcVerifier::new(expanded).unwrap(), 1, jwks(false))
        .await
        .is_err());
    assert_eq!(a.approved_jwks().await.unwrap().0, 1);
    host.idp.mode.store(6, Ordering::SeqCst);
    let (cookie, csrf) = host.complete().await;
    assert_eq!(host.access(1, &cookie).await, 200);
    // Old key is rejected after the reviewed replacement on either replica.
    host.idp.mode.store(0, Ordering::SeqCst);
    assert_eq!(
        host.refresh(1, &cookie, &csrf, 1)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(host.logout(1, &cookie, &csrf).await.status(), 204);
    assert_eq!(a.approve_jwks(&verifier, 1, jwks(false)).await.unwrap(), 2);
    let (cookie, csrf) = host.complete().await;
    host.idp.mode.store(2, Ordering::SeqCst);
    assert_eq!(
        host.refresh(0, &cookie, &csrf, 1)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    host.close().await;
}

fn owned_pg_url() -> String {
    std::env::var("TASKLOOM_BROWSER_TEST_PG_URL").expect("owned fresh PostgreSQL database URL")
}
#[tokio::test]
#[ignore = "requires caller-owned fresh TASKLOOM_BROWSER_TEST_PG_URL"]
async fn postgres_shared_real_http_contract() {
    run_cross_replica_contract(Harness::new(Some(owned_pg_url())).await).await;
}
#[tokio::test]
#[ignore = "requires caller-owned fresh TASKLOOM_BROWSER_TEST_PG_URL"]
async fn postgres_unknown_exchange_and_refresh_survive_reconstruction() {
    run_unknown_contract(Harness::new(Some(owned_pg_url())).await).await;
}
#[tokio::test]
#[ignore = "requires caller-owned fresh TASKLOOM_BROWSER_TEST_PG_URL"]
async fn postgres_admin_revoke_during_paused_refresh_cannot_revive() {
    run_admin_race(Harness::new(Some(owned_pg_url())).await, false).await;
}
#[tokio::test]
#[ignore = "requires caller-owned fresh TASKLOOM_BROWSER_TEST_PG_URL"]
async fn postgres_admin_disable_during_paused_refresh_cannot_revive() {
    run_admin_race(Harness::new(Some(owned_pg_url())).await, true).await;
}

#[tokio::test]
async fn sqlite_secrets_are_aead_encrypted_and_session_transplants_fail_closed() {
    let host = Harness::new(None).await;
    let (a, _) = host.complete().await;
    let (b, _) = host.complete().await;
    let pool = sqlx::AnyPool::connect(&host.url).await.unwrap();
    let row=sqlx::query("SELECT object_id,body FROM taskloom_records WHERE family='app_object' AND object_id LIKE 'browser-%'").fetch_one(&pool).await.unwrap();
    let id: String = row.get("object_id");
    let raw: String = row.get("body");
    assert!(
        !raw.contains("tlm_")
            && !raw.contains("private-refresh-")
            && !raw.contains("never-persist-provider-access")
    );
    for secret in host
        .idp
        .verifiers
        .lock()
        .unwrap()
        .iter()
        .chain(host.idp.refresh.lock().unwrap().keys())
    {
        assert!(!raw.contains(secret));
    }
    let mut envelope: Value = serde_json::from_str(&raw).unwrap();
    let ah = hex::encode(Sha256::digest(a.split('=').nth(1).unwrap().as_bytes()));
    let bh = hex::encode(Sha256::digest(b.split('=').nth(1).unwrap().as_bytes()));
    let ap = envelope["value"]["sessions"][&ah]["payload"].clone();
    let bp = envelope["value"]["sessions"][&bh]["payload"].clone();
    envelope["value"]["sessions"][&ah]["payload"] = bp;
    envelope["value"]["sessions"][&bh]["payload"] = ap;
    sqlx::query("UPDATE taskloom_records SET body=$1 WHERE object_id=$2")
        .bind(envelope.to_string())
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(host.access(0, &a).await, 401);
    assert_eq!(host.access(1, &b).await, 401);
    sqlx::query("UPDATE taskloom_records SET body=$1 WHERE object_id=$2")
        .bind(&raw)
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(host.access(1, &a).await, 200);
    // Change one byte without changing nonce, AAD or trusted host key.
    let mut envelope: Value = serde_json::from_str(&raw).unwrap();
    let cipher = envelope["value"]["sessions"][&ah]["payload"]["bytes"]
        .as_str()
        .unwrap();
    let mut bytes = base64::engine::general_purpose::STANDARD
        .decode(cipher)
        .unwrap();
    bytes[0] ^= 1;
    envelope["value"]["sessions"][&ah]["payload"]["bytes"] =
        json!(base64::engine::general_purpose::STANDARD.encode(bytes));
    sqlx::query("UPDATE taskloom_records SET body=$1 WHERE object_id=$2")
        .bind(envelope.to_string())
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(host.access(0, &a).await, 401);
    pool.close().await;
    host.close().await;
}
#[tokio::test]
async fn sqlite_changed_host_key_is_refused_and_unknown_refresh_checks_nonce() {
    let host = Harness::new(None).await;
    let (cookie, csrf) = host.complete().await;
    std::env::set_var(
        &host.shared.encryption_key_env,
        base64::engine::general_purpose::STANDARD.encode([43; 32]),
    );
    assert!(BrowserLogin::new_shared(
        host.config.clone(),
        Arc::new(OidcVerifier::new(policy()).unwrap()),
        &host.second_db,
        host.shared.clone()
    )
    .await
    .is_err());
    assert_eq!(host.access(1, &cookie).await, 200);
    host.idp.mode.store(5, Ordering::SeqCst);
    assert_eq!(
        host.refresh(0, &cookie, &csrf, 1)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        host.inspect(1, &cookie).await["reauthentication_required"],
        true
    );
    host.close().await;
}

#[tokio::test]
async fn sqlite_logout_tombstone_survives_identity_revoke_failure_and_explicit_completion() {
    let host = Harness::new(None).await;
    let (cookie, csrf) = host.complete().await;
    let pool = sqlx::AnyPool::connect(&host.url).await.unwrap();
    let original: String = sqlx::query_scalar(
        "SELECT body FROM taskloom_records WHERE family='identity' AND object_id='catalog'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE taskloom_records SET body='{}' WHERE family='identity' AND object_id='catalog'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let failed = host.logout(0, &cookie, &csrf).await;
    assert!(!failed.status().is_success());
    assert!(!failed.headers().contains_key(header::SET_COOKIE));
    assert_eq!(host.access(1, &cookie).await, 401);
    sqlx::query(
        "UPDATE taskloom_records SET body=$1 WHERE family='identity' AND object_id='catalog'",
    )
    .bind(original)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        host.inspect(1, &cookie).await["reauthentication_required"],
        true
    );
    assert_eq!(host.logout(1, &cookie, &csrf).await.status(), 204);
    assert!(host
        .db
        .identities()
        .snapshot()
        .await
        .unwrap()
        .tokens
        .values()
        .all(|t| t.revoked));
    assert_eq!(host.access(0, &cookie).await, 401);
    pool.close().await;
    host.close().await;
}
#[tokio::test]
async fn sqlite_expired_id_token_requires_explicit_csrf_generation_refresh() {
    let host = Harness::new(None).await;
    host.idp.mode.store(7, Ordering::SeqCst);
    let (cookie, csrf) = host.complete().await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let session = host.inspect(1, &cookie).await;
    assert_eq!(session["authenticated"], false);
    assert_eq!(session["refresh_required"], true);
    assert_eq!(host.access(1, &cookie).await, 401);
    assert_eq!(
        host.refresh(0, &cookie, "wrong-csrf", 1)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        host.refresh(0, &cookie, &csrf, 0)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        host.refresh(0, &cookie, &csrf, 1)
            .header(header::ORIGIN, "https://attacker.invalid")
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(host.idp.refreshes.load(Ordering::SeqCst), 0);
    host.idp.mode.store(0, Ordering::SeqCst);
    assert_eq!(
        host.refresh(1, &cookie, &csrf, 1)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(host.access(0, &cookie).await, 200);
    host.close().await;
}

async fn mount_foreign(
    host: &mut Harness,
    db: &SqlDatabase,
    shared: SharedBrowserLoginConfig,
) -> usize {
    let login = BrowserLogin::new_shared(
        host.config.clone(),
        Arc::new(OidcVerifier::new(policy()).unwrap()),
        db,
        shared,
    )
    .await
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let index = host.bases.len();
    host.bases
        .push(format!("http://{}", listener.local_addr().unwrap()));
    let router = Harness::router(login.clone(), db.identities());
    host.logins.push(login);
    host.servers.push(tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap()
    }));
    index
}
#[tokio::test]
async fn sqlite_source_and_namespace_aad_refuse_transplants() {
    let mut host = Harness::new(None).await;
    let (cookie, _) = host.complete().await;
    let pool = sqlx::AnyPool::connect(&host.url).await.unwrap();
    let original:String=sqlx::query_scalar("SELECT body FROM taskloom_records WHERE family='app_object' AND object_id LIKE 'browser-%'").fetch_one(&pool).await.unwrap();
    let original: Value = serde_json::from_str(&original).unwrap();
    let mut shared = host.shared.clone();
    shared.namespace = uuid::Uuid::new_v4().simple().to_string();
    let db = host.second_db.clone();
    let namespace_replica = mount_foreign(&mut host, &db, shared).await;
    let row=sqlx::query("SELECT object_id,body FROM taskloom_records WHERE family='app_object' AND object_id LIKE 'browser-%' AND object_id!=$1").bind(original["id"].as_str().unwrap()).fetch_one(&pool).await.unwrap();
    let id: String = row.get("object_id");
    let raw: String = row.get("body");
    let mut envelope: Value = serde_json::from_str(&raw).unwrap();
    envelope["value"]["sessions"] = original["value"]["sessions"].clone();
    sqlx::query("UPDATE taskloom_records SET body=$1 WHERE object_id=$2")
        .bind(envelope.to_string())
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let response = host
        .client
        .get(format!("{}/auth/session", host.bases[namespace_replica]))
        .header(header::COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    let dir = tempfile::tempdir().unwrap();
    let source_url = SqlDatabase::sqlite_url(dir.path().join("other.sqlite")).unwrap();
    let source = SqlDatabase::connect(&source_url, DatabaseOptions::default())
        .await
        .unwrap();
    source.migrate().await.unwrap();
    let shared = host.shared.clone();
    let source_replica = mount_foreign(&mut host, &source, shared).await;
    let source_pool = sqlx::AnyPool::connect(&source_url).await.unwrap();
    let row=sqlx::query("SELECT object_id,body FROM taskloom_records WHERE family='app_object' AND object_id LIKE 'browser-%'").fetch_one(&source_pool).await.unwrap();
    let id: String = row.get("object_id");
    let raw: String = row.get("body");
    let mut envelope: Value = serde_json::from_str(&raw).unwrap();
    envelope["value"]["sessions"] = original["value"]["sessions"].clone();
    sqlx::query("UPDATE taskloom_records SET body=$1 WHERE object_id=$2")
        .bind(envelope.to_string())
        .bind(id)
        .execute(&source_pool)
        .await
        .unwrap();
    let response = host
        .client
        .get(format!("{}/auth/session", host.bases[source_replica]))
        .header(header::COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    assert_eq!(host.access(1, &cookie).await, 200);
    source_pool.close().await;
    pool.close().await;
    host.close().await;
    source.close().await;
}

#[tokio::test]
async fn sqlite_shared_approved_keys_cas_and_fixed_subject() {
    run_shared_keys(Harness::new(None).await).await;
}
#[tokio::test]
#[ignore = "requires caller-owned fresh TASKLOOM_BROWSER_TEST_PG_URL"]
async fn postgres_shared_approved_keys_cas_and_fixed_subject() {
    run_shared_keys(Harness::new(Some(owned_pg_url())).await).await;
}

#[tokio::test]
#[ignore = "internal fresh-process helper, invoked by the unknown-result contract"]
async fn shared_process_child_helper() {
    let mode = std::env::var("TASKLOOM_BROWSER_CHILD_MODE").expect("internal fresh-process mode");
    let config: BrowserLoginConfig =
        serde_json::from_str(&std::env::var("TASKLOOM_BROWSER_CHILD_CONFIG").unwrap()).unwrap();
    let shared: SharedBrowserLoginConfig =
        serde_json::from_str(&std::env::var("TASKLOOM_BROWSER_CHILD_SHARED").unwrap()).unwrap();
    assert!(config.allow_http_loopback_for_tests);
    let db = SqlDatabase::connect(
        &std::env::var("TASKLOOM_BROWSER_CHILD_URL").unwrap(),
        DatabaseOptions::default(),
    )
    .await
    .unwrap();
    let login = BrowserLogin::new_shared(
        config.clone(),
        Arc::new(OidcVerifier::new(policy()).unwrap()),
        &db,
        shared,
    )
    .await
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let router = login::router(login.clone());
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let response = if mode == "session" {
        let response = client
            .get(format!("{base}/auth/session"))
            .header(
                header::COOKIE,
                std::env::var("TASKLOOM_BROWSER_CHILD_COOKIE").unwrap(),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let value: Value = response.json().await.unwrap();
        assert_eq!(value["authenticated"], true);
        assert_eq!(value["refresh_generation"], 1);
        login.shutdown().await.unwrap();
        server.abort();
        let _ = server.await;
        db.close().await;
        return;
    } else if mode == "exchange" {
        let callback =
            reqwest::Url::parse(&std::env::var("TASKLOOM_BROWSER_CHILD_CALLBACK").unwrap())
                .unwrap();
        client
            .get(format!(
                "{base}{}?{}",
                callback.path(),
                callback.query().unwrap()
            ))
            .header(
                header::COOKIE,
                std::env::var("TASKLOOM_BROWSER_CHILD_BINDING").unwrap(),
            )
            .send()
            .await
            .unwrap()
    } else {
        assert_eq!(mode, "refresh");
        let origin = reqwest::Url::parse(&config.redirect_uri)
            .unwrap()
            .origin()
            .ascii_serialization();
        client
            .post(format!("{base}/auth/refresh"))
            .header(
                header::COOKIE,
                std::env::var("TASKLOOM_BROWSER_CHILD_COOKIE").unwrap(),
            )
            .header(header::ORIGIN, origin)
            .header(
                "x-taskloom-csrf",
                std::env::var("TASKLOOM_BROWSER_CHILD_CSRF").unwrap(),
            )
            .header("x-taskloom-refresh-generation", 1)
            .send()
            .await
            .unwrap()
    };
    assert_eq!(response.status(), 401);
    login.shutdown().await.unwrap();
    server.abort();
    let _ = server.await;
    db.close().await;
}
