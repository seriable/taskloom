use std::sync::Arc;

use axum::{
    extract::{DefaultBodyLimit, Path, Query, Request, State},
    http::{header, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};

use super::super::rag::{self, CorpusStore, Document, RetrievalQuery, WindowChunker};
use super::super::{ApprovalDecision, RecoveryDecision, RuntimeError};
use super::{config::config_error, AppWorkflowRequest, Application};

type ApiResult = Result<Json<Value>, ApiError>;
pub struct ApiError(RuntimeError);
impl From<RuntimeError> for ApiError {
    fn from(error: RuntimeError) -> Self {
        Self(error)
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self.0 {
            RuntimeError::Configuration(_)
            | RuntimeError::Protocol(_)
            | RuntimeError::Budget(_) => StatusCode::BAD_REQUEST,
            RuntimeError::Permission(_) => StatusCode::FORBIDDEN,
            RuntimeError::Conflict(_) => StatusCode::CONFLICT,
            RuntimeError::StorageLimit(_) => StatusCode::INSUFFICIENT_STORAGE,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, Json(json!({"error":self.0.to_string()}))).into_response()
    }
}
/// Bearer-authenticated single-operator API. The static UI contains no token;
/// it asks the operator for one and retains it only in page memory.
pub fn router(app: Arc<Application>, token: String) -> Result<Router, RuntimeError> {
    if token.len() < 16 || token.len() > 4096 || token.bytes().any(|b| b.is_ascii_whitespace()) {
        return Err(config_error(
            "API token must contain 16..=4096 non-whitespace bytes",
        ));
    }
    let api = Router::new()
        .route("/runs", get(list).post(start))
        .route("/runs/{id}", get(inspect))
        .route("/runs/{id}/events", get(events))
        .route("/runs/{id}/resume", post(resume))
        .route("/runs/{id}/pause", post(pause))
        .route("/runs/{id}/cancel", post(cancel))
        .route("/runs/{id}/approvals/{ticket}", post(decide))
        .route("/runs/{id}/reconcile/{call}", post(reconcile))
        .route("/runs/{id}/report", get(report))
        .route("/diagnostics/{kind}/{id}", get(diagnostics))
        .route("/diagnostics/{kind}/{id}/export", post(export_diagnostics))
        .route("/roles", get(roles))
        .route("/setup", get(setup_defaults))
        .route("/setup/validate", post(validate_setup))
        .route("/templates", get(templates))
        .route(
            "/templates/{mount}/{template}/preview",
            post(preview_template),
        )
        .route("/templates/{mount}/{template}/runs", post(start_template))
        .route("/workflows", get(workflows).post(start_workflow))
        .route("/workflow-design/preview", post(preview_workflow))
        .route("/workflow-design/launch", post(launch_workflow))
        .route("/workflows/{id}", get(workflow))
        .route("/workflows/{id}/events", get(workflow_events))
        .route("/workflows/{id}/resume", post(resume_workflow))
        .route("/workflows/{id}/pause", post(pause_workflow))
        .route("/workflows/{id}/cancel", post(cancel_workflow))
        .route(
            "/workflows/{id}/nodes/{node}/approvals/{ticket}",
            post(decide_workflow),
        )
        .route(
            "/workflows/{id}/nodes/{node}/reconcile/{call}",
            post(reconcile_workflow),
        )
        .route("/sessions", get(sessions).post(create_session))
        .route("/sessions/{id}", get(session))
        .route("/sessions/{id}/turns", post(start_turn))
        .route("/sessions/{id}/memory-turns", post(start_memory_turn))
        .route("/memory", get(memory_snapshot))
        .route("/memory/recall", post(memory_recall))
        .route("/memory/extract", post(memory_extract))
        .route("/memory/review", post(memory_review))
        .route("/memory/edit", post(memory_edit))
        .route("/memory/forget", post(memory_forget))
        .route("/sessions/{id}/resume", post(resume_session))
        .route("/sessions/{id}/pause", post(pause_session))
        .route("/sessions/{id}/cancel", post(cancel_session))
        .route("/sessions/{id}/abandon", post(abandon_session))
        .route("/sessions/{id}/approvals/{ticket}", post(decide_session))
        .route("/sessions/{id}/reconcile/{call}", post(reconcile_session))
        .route("/knowledge", get(knowledge).post(import))
        .route("/knowledge/{id}", axum::routing::delete(remove))
        .route("/knowledge/search", post(search))
        .route("/retrieval", get(retrieval_status))
        .route("/retrieval/index", post(build_index))
        .route("/retrieval/index/update", post(update_index))
        .route(
            "/retrieval/index/update/abandon",
            post(abandon_index_update),
        )
        .route("/retrieval/explain", post(explain_retrieval))
        .route("/retrieval/validate", post(validate_retrieval))
        .route("/knowledge/web", post(import_web))
        .route("/knowledge/pdf", post(import_pdf))
        .route("/research/search", post(web_search))
        .route("/research/capabilities", get(research_capabilities))
        .merge(queue_routes())
        .merge(operation_routes())
        .route_layer(middleware::from_fn_with_state(
            Arc::new(token),
            authenticate,
        ));
    Ok(Router::new()
        .route("/", get(|| async { Html(include_str!("ui.html")) }))
        .route(
            "/planning-json.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("planning-json.js"),
                )
            }),
        )
        .route(
            "/planning.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("planning.js"),
                )
            }),
        )
        .route(
            "/orchestration.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("orchestration.js"),
                )
            }),
        )
        .route(
            "/research.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("research.js"),
                )
            }),
        )
        .route(
            "/diagnostics.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("diagnostics.js"),
                )
            }),
        )
        .nest("/api", api)
        .layer(DefaultBodyLimit::max(1024 * 1024))
        .layer(middleware::from_fn(security_headers))
        .with_state(app))
}
fn operation_routes() -> Router<Arc<Application>> {
    #[cfg(feature = "database")]
    {
        Router::new()
            .route("/operations", get(operation_snapshot))
            .route("/operations/metrics", get(operation_metrics))
    }
    #[cfg(not(feature = "database"))]
    {
        Router::new()
    }
}
#[cfg(feature = "database")]
async fn operation_snapshot(State(app): State<Arc<Application>>) -> ApiResult {
    Ok(Json(
        serde_json::to_value(super::operations::snapshot(&app).await?)
            .map_err(crate::runtime::store::storage)?,
    ))
}
#[cfg(feature = "database")]
async fn operation_metrics(
    State(app): State<Arc<Application>>,
) -> Result<impl IntoResponse, ApiError> {
    Ok((
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        super::operations::prometheus(&super::operations::snapshot(&app).await?),
    ))
}
fn queue_routes() -> Router<Arc<Application>> {
    #[cfg(feature = "database")]
    {
        super::queue::routes()
    }
    #[cfg(not(feature = "database"))]
    {
        Router::new()
    }
}
pub async fn serve(
    listener: tokio::net::TcpListener,
    app: Arc<Application>,
    token: String,
) -> Result<(), RuntimeError> {
    let router = router(app, token)?;
    axum::serve(listener, router)
        .await
        .map_err(super::super::store::storage)
}
async fn authenticate(
    State(expected): State<Arc<String>>,
    request: Request,
    next: Next,
) -> Response {
    let actual = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .unwrap_or("")
        .as_bytes();
    let bytes = expected.as_bytes();
    let mut difference = actual.len() ^ bytes.len();
    for (index, byte) in bytes.iter().enumerate() {
        difference |= usize::from(byte ^ actual.get(index).copied().unwrap_or(0));
    }
    if difference != 0 {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":"valid bearer token required"})),
        )
            .into_response()
    } else {
        next.run(request).await
    }
}
pub(super) async fn security_headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    headers.insert(
        "x-content-type-options",
        header::HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        "referrer-policy",
        header::HeaderValue::from_static("no-referrer"),
    );
    headers.entry("content-security-policy").or_insert(header::HeaderValue::from_static("default-src 'none'; script-src 'self' 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'"));
    response
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    id: String,
    prompt: String,
}
async fn start(
    State(app): State<Arc<Application>>,
    Json(input): Json<Start>,
) -> Result<impl IntoResponse, ApiError> {
    let state = app.start(&input.id, &input.prompt).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({"run_id":input.id,"revision":state.revision})),
    ))
}
async fn list(State(app): State<Arc<Application>>) -> ApiResult {
    Ok(Json(json!({"runs":app.list().await?,"limit":1000})))
}
async fn inspect(State(app): State<Arc<Application>>, Path(id): Path<String>) -> ApiResult {
    Ok(Json(
        json!({"state":app.inspect(&id).await?,"job":app.job(&id)?}),
    ))
}
#[derive(Deserialize, Default)]
struct EventQuery {
    #[serde(default)]
    after: usize,
}
async fn events(
    State(app): State<Arc<Application>>,
    Path(id): Path<String>,
    Query(query): Query<EventQuery>,
) -> ApiResult {
    let state = app.inspect(&id).await?;
    let events = state
        .report
        .events
        .iter()
        .skip(query.after)
        .take(200)
        .collect::<Vec<_>>();
    let next = query.after.saturating_add(events.len());
    Ok(Json(
        json!({"events":events,"next":next,"revision":state.revision,"job":app.job(&id)?}),
    ))
}
async fn resume(State(app): State<Arc<Application>>, Path(id): Path<String>) -> ApiResult {
    app.resume(&id).await?;
    Ok(Json(json!({"accepted":true})))
}
async fn pause(State(app): State<Arc<Application>>, Path(id): Path<String>) -> ApiResult {
    app.pause(&id)?;
    Ok(Json(json!({"accepted":true})))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Actor {
    actor: String,
    note: String,
}
async fn cancel(
    State(app): State<Arc<Application>>,
    Path(id): Path<String>,
    Json(actor): Json<Actor>,
) -> ApiResult {
    app.cancel(&id, &actor.actor, &actor.note).await?;
    Ok(Json(json!({"accepted":true})))
}
async fn decide(
    State(app): State<Arc<Application>>,
    Path((id, ticket)): Path<(String, String)>,
    Json(decision): Json<ApprovalDecision>,
) -> ApiResult {
    Ok(Json(
        json!({"state":app.decide(&id,&ticket,decision).await?}),
    ))
}
async fn reconcile(
    State(app): State<Arc<Application>>,
    Path((id, call)): Path<(String, String)>,
    Json(decision): Json<RecoveryDecision>,
) -> ApiResult {
    Ok(Json(
        json!({"state":app.reconcile(&id,&call,decision).await?}),
    ))
}
async fn report(State(app): State<Arc<Application>>, Path(id): Path<String>) -> ApiResult {
    Ok(Json(super::verify_report_with_provenance(
        &app.inspect(&id).await?,
    )?))
}
async fn roles(State(app): State<Arc<Application>>) -> ApiResult {
    Ok(Json(
        json!({"roles":app.registered_roles().collect::<Vec<_>>()}),
    ))
}
async fn setup_defaults(State(app): State<Arc<Application>>) -> ApiResult {
    Ok(Json(json!({
        "defaults":super::AppConfig::default(),
        "active_model":app.config.model,
        "active_tools":app.tools.definitions(&app.policy),
        "active_roles":app.registered_roles().collect::<Vec<_>>(),
        "templates":app.skill_templates(),
        "workflow_defaults":crate::runtime::workflow::WorkflowLimits {
            max_cost_micros:app.config.limits.max_cost_micros,
            ..Default::default()
        },
        "configuration_applied":false
    })))
}
async fn validate_setup(Json(config): Json<super::AppConfig>) -> ApiResult {
    Ok(Json(
        serde_json::to_value(super::preview_configuration(config)?)
            .map_err(crate::runtime::store::storage)?,
    ))
}
async fn preview_template(
    State(app): State<Arc<Application>>,
    Path((mount, template)): Path<(String, String)>,
    Json(input): Json<super::AppTemplateRequest>,
) -> ApiResult {
    Ok(Json(
        serde_json::to_value(app.preview_skill_template(&mount, &template, input)?)
            .map_err(crate::runtime::store::storage)?,
    ))
}
async fn preview_workflow(
    State(app): State<Arc<Application>>,
    Json(input): Json<AppWorkflowRequest>,
) -> ApiResult {
    Ok(Json(
        serde_json::to_value(app.preview_workflow(input)?)
            .map_err(crate::runtime::store::storage)?,
    ))
}
async fn launch_workflow(
    State(app): State<Arc<Application>>,
    Json(input): Json<super::AppWorkflowLaunch>,
) -> Result<impl IntoResponse, ApiError> {
    let state = app.launch_workflow(input).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({"workflow_id":state.id,"revision":state.revision})),
    ))
}
async fn diagnostics(
    State(app): State<Arc<Application>>,
    Path((kind, id)): Path<(String, String)>,
) -> ApiResult {
    let target = super::DiagnosticTarget::parse(&kind)?;
    let snapshot = app.diagnostic_snapshot(target, &id).await?;
    Ok(Json(
        json!({"billing_boundaries":snapshot.billing_boundaries(),"export_binding":super::diagnostics::export_binding(&app.config,&snapshot)?,"export_destination":app.config.observability.as_ref().and_then(|c|c.otlp.as_ref()).map(|c|&c.endpoint),"snapshot":snapshot,"export_configured":app.telemetry.is_some()}),
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportDiagnostics {
    source_revision_key: String,
    export_binding: String,
}
async fn export_diagnostics(
    State(app): State<Arc<Application>>,
    Path((kind, id)): Path<(String, String)>,
    Json(input): Json<ExportDiagnostics>,
) -> ApiResult {
    let exporter = app
        .telemetry
        .as_ref()
        .ok_or_else(|| config_error("OTLP export is not configured by the host"))?;
    let snapshot = app
        .diagnostic_snapshot(super::DiagnosticTarget::parse(&kind)?, &id)
        .await?;
    if input.source_revision_key != snapshot.source_revision_key
        || Some(input.export_binding) != super::diagnostics::export_binding(&app.config, &snapshot)?
    {
        return Err(RuntimeError::Conflict(
            "diagnostic journal revisions changed; inspect again before export".into(),
        )
        .into());
    }
    Ok(Json(
        serde_json::to_value(exporter.export(&snapshot).await?)
            .map_err(crate::runtime::store::storage)?,
    ))
}
async fn templates(State(app): State<Arc<Application>>) -> ApiResult {
    Ok(Json(app.skill_templates()))
}
async fn start_template(
    State(app): State<Arc<Application>>,
    Path((mount, template)): Path<(String, String)>,
    Json(input): Json<super::AppTemplateRequest>,
) -> ApiResult {
    Ok(Json(
        json!({"state":app.start_skill_template(&mount,&template,input).await?}),
    ))
}
async fn workflows(State(app): State<Arc<Application>>) -> ApiResult {
    Ok(Json(
        json!({"workflows":app.list_workflows().await?,"limit":1000}),
    ))
}
async fn workflow(State(app): State<Arc<Application>>, Path(id): Path<String>) -> ApiResult {
    let state = app.workflow(&id).await?;
    Ok(Json(
        json!({"budget":state.budget()?,"state":state,"job":app.workflow_job(&id)?}),
    ))
}
async fn workflow_events(
    State(app): State<Arc<Application>>,
    Path(id): Path<String>,
    Query(query): Query<EventQuery>,
) -> ApiResult {
    let state = app.workflow(&id).await?;
    let events = state
        .events
        .iter()
        .skip(query.after)
        .take(200)
        .collect::<Vec<_>>();
    let next = query.after.saturating_add(events.len());
    Ok(Json(
        json!({"events":events,"next":next,"revision":state.revision,"job":app.workflow_job(&id)?}),
    ))
}
async fn start_workflow(
    State(app): State<Arc<Application>>,
    Json(input): Json<AppWorkflowRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let state = app.start_workflow(input).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({"workflow_id":state.id,"revision":state.revision})),
    ))
}
async fn resume_workflow(State(app): State<Arc<Application>>, Path(id): Path<String>) -> ApiResult {
    app.resume_workflow(&id).await?;
    Ok(Json(json!({"accepted":true})))
}
async fn pause_workflow(State(app): State<Arc<Application>>, Path(id): Path<String>) -> ApiResult {
    app.pause_workflow(&id)?;
    Ok(Json(json!({"accepted":true})))
}
async fn cancel_workflow(
    State(app): State<Arc<Application>>,
    Path(id): Path<String>,
    Json(actor): Json<Actor>,
) -> ApiResult {
    app.cancel_workflow(&id, &actor.actor, &actor.note).await?;
    Ok(Json(json!({"accepted":true})))
}
async fn decide_workflow(
    State(app): State<Arc<Application>>,
    Path((id, node, ticket)): Path<(String, String, String)>,
    Json(decision): Json<ApprovalDecision>,
) -> ApiResult {
    Ok(Json(
        json!({"state":app.decide_workflow(&id,&node,&ticket,decision).await?}),
    ))
}
async fn reconcile_workflow(
    State(app): State<Arc<Application>>,
    Path((id, node, call)): Path<(String, String, String)>,
    Json(decision): Json<RecoveryDecision>,
) -> ApiResult {
    Ok(Json(
        json!({"state":app.reconcile_workflow(&id,&node,&call,decision).await?}),
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Identity {
    id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Turn {
    turn_id: String,
    prompt: String,
}
async fn sessions(State(app): State<Arc<Application>>) -> ApiResult {
    Ok(Json(
        json!({"sessions":app.list_sessions().await?,"limit":1000}),
    ))
}
async fn session(State(app): State<Arc<Application>>, Path(id): Path<String>) -> ApiResult {
    Ok(Json(
        json!({"session":app.session(&id).await?,"job":app.session_job(&id)?}),
    ))
}
async fn create_session(
    State(app): State<Arc<Application>>,
    Json(input): Json<Identity>,
) -> Result<impl IntoResponse, ApiError> {
    Ok((
        StatusCode::CREATED,
        Json(json!({"session":app.create_session(&input.id).await?})),
    ))
}
async fn start_turn(
    State(app): State<Arc<Application>>,
    Path(id): Path<String>,
    Json(input): Json<Turn>,
) -> Result<impl IntoResponse, ApiError> {
    let state = app
        .start_session_turn(&id, &input.turn_id, &input.prompt)
        .await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({"run_id":state.report.run_id,"revision":state.revision})),
    ))
}
async fn resume_session(State(app): State<Arc<Application>>, Path(id): Path<String>) -> ApiResult {
    app.resume_session(&id).await?;
    Ok(Json(json!({"accepted":true})))
}
async fn start_memory_turn(
    State(app): State<Arc<Application>>,
    Path(id): Path<String>,
    Json(input): Json<Turn>,
) -> ApiResult {
    let state = app
        .start_session_turn_with_memory(&id, &input.turn_id, &input.prompt)
        .await?;
    Ok(Json(
        json!({"run_id":state.report.run_id,"revision":state.revision}),
    ))
}
async fn memory_snapshot(State(app): State<Arc<Application>>) -> ApiResult {
    Ok(Json(
        serde_json::to_value(app.memory_snapshot().await?).map_err(super::super::store::storage)?,
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MemoryQuery {
    text: String,
}
async fn memory_recall(
    State(app): State<Arc<Application>>,
    Json(input): Json<MemoryQuery>,
) -> ApiResult {
    Ok(Json(
        serde_json::to_value(app.recall_memory(&input.text).await?)
            .map_err(super::super::store::storage)?,
    ))
}
async fn memory_extract(
    State(app): State<Arc<Application>>,
    Json(input): Json<super::MemoryExtract>,
) -> ApiResult {
    Ok(Json(
        serde_json::to_value(app.extract_memory(input).await?)
            .map_err(super::super::store::storage)?,
    ))
}
async fn memory_review(
    State(app): State<Arc<Application>>,
    Json(input): Json<super::MemoryReview>,
) -> ApiResult {
    Ok(Json(
        serde_json::to_value(app.review_memory(input).await?)
            .map_err(super::super::store::storage)?,
    ))
}
async fn memory_edit(
    State(app): State<Arc<Application>>,
    Json(input): Json<super::MemoryEdit>,
) -> ApiResult {
    Ok(Json(
        serde_json::to_value(app.edit_memory(input).await?)
            .map_err(super::super::store::storage)?,
    ))
}
async fn memory_forget(
    State(app): State<Arc<Application>>,
    Json(input): Json<super::MemoryForget>,
) -> ApiResult {
    Ok(Json(
        serde_json::to_value(app.forget_memory(input).await?)
            .map_err(super::super::store::storage)?,
    ))
}
async fn pause_session(State(app): State<Arc<Application>>, Path(id): Path<String>) -> ApiResult {
    app.pause_session(&id)?;
    Ok(Json(json!({"accepted":true})))
}
async fn cancel_session(
    State(app): State<Arc<Application>>,
    Path(id): Path<String>,
    Json(actor): Json<Actor>,
) -> ApiResult {
    app.cancel_session(&id, &actor.actor, &actor.note).await?;
    Ok(Json(json!({"accepted":true})))
}
async fn abandon_session(
    State(app): State<Arc<Application>>,
    Path(id): Path<String>,
    Json(actor): Json<Actor>,
) -> ApiResult {
    Ok(Json(
        json!({"session":app.abandon_session(&id,&actor.actor,&actor.note).await?}),
    ))
}
async fn decide_session(
    State(app): State<Arc<Application>>,
    Path((id, ticket)): Path<(String, String)>,
    Json(decision): Json<ApprovalDecision>,
) -> ApiResult {
    Ok(Json(
        json!({"state":app.decide_session(&id,&ticket,decision).await?}),
    ))
}
async fn reconcile_session(
    State(app): State<Arc<Application>>,
    Path((id, call)): Path<(String, String)>,
    Json(decision): Json<RecoveryDecision>,
) -> ApiResult {
    Ok(Json(
        json!({"state":app.reconcile_session(&id,&call,decision).await?}),
    ))
}
async fn knowledge(State(app): State<Arc<Application>>) -> ApiResult {
    let snapshot = app.corpus.snapshot().await?;
    let documents = snapshot
        .documents
        .values()
        .map(|d| json!({"id":d.id,"title":d.title,"source":d.source,"bytes":d.text.len()}))
        .collect::<Vec<_>>();
    Ok(Json(
        json!({"revision":snapshot.revision,"documents":documents,"chunks":snapshot.chunks.len()}),
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Import {
    document: Document,
    expected_revision: Option<u64>,
}
async fn import(State(app): State<Arc<Application>>, Json(input): Json<Import>) -> ApiResult {
    let snapshot = rag::ingest(
        app.corpus.as_ref(),
        input.document,
        &WindowChunker::default(),
        input.expected_revision,
    )
    .await?;
    Ok(Json(
        json!({"revision":snapshot.revision,"documents":snapshot.documents.len(),"chunks":snapshot.chunks.len()}),
    ))
}
#[derive(Deserialize)]
struct Revision {
    expected_revision: Option<u64>,
}
async fn remove(
    State(app): State<Arc<Application>>,
    Path(id): Path<String>,
    Query(query): Query<Revision>,
) -> ApiResult {
    let snapshot = app.corpus.remove(&id, query.expected_revision).await?;
    Ok(Json(json!({"revision":snapshot.revision})))
}
async fn search(
    State(app): State<Arc<Application>>,
    Json(query): Json<RetrievalQuery>,
) -> ApiResult {
    Ok(Json(
        serde_json::to_value(
            rag::search(app.corpus.as_ref(), app.retriever.as_ref(), &query).await?,
        )
        .map_err(super::super::store::storage)?,
    ))
}
async fn retrieval_status(State(app): State<Arc<Application>>) -> ApiResult {
    let mut status = super::retrieval::index_status_with_stores(&app.config, &app.stores).await?;
    status["active_retrieval_binding"] = json!(app.retriever.identity());
    Ok(Json(status))
}
async fn validate_retrieval(Json(config): Json<super::AppRetrieval>) -> ApiResult {
    config.validate()?;
    Ok(Json(
        json!({"configuration":config,"configuration_binding":super::super::state::fingerprint(&config)?,
        "applied":false,"next_step":"Replace the retrieval property in the host config and restart. No credentials were loaded and no provider was contacted."}),
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IndexBuild {
    expected_revision: u64,
    expected_binding: String,
}
async fn update_index(
    State(app): State<Arc<Application>>,
    Json(input): Json<IndexBuild>,
) -> ApiResult {
    Ok(Json(
        super::retrieval::generation_update_with_stores(
            &app.config,
            &app.stores,
            input.expected_revision,
            &input.expected_binding,
        )
        .await?,
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IndexAbandon {
    expected_revision: u64,
    intent_binding: String,
    note: String,
}
async fn abandon_index_update(
    State(app): State<Arc<Application>>,
    Json(input): Json<IndexAbandon>,
) -> ApiResult {
    Ok(Json(
        super::retrieval::generation_abandon_with_stores(
            &app.config,
            &app.stores,
            input.expected_revision,
            &input.intent_binding,
            &input.note,
        )
        .await?,
    ))
}
async fn build_index(
    State(app): State<Arc<Application>>,
    Json(input): Json<IndexBuild>,
) -> ApiResult {
    Ok(Json(
        super::retrieval::build_index_with_stores(
            &app.config,
            &app.stores,
            input.expected_revision,
            &input.expected_binding,
        )
        .await?,
    ))
}
async fn explain_retrieval(
    State(app): State<Arc<Application>>,
    Json(query): Json<RetrievalQuery>,
) -> ApiResult {
    query.validate()?;
    Ok(Json(json!({"original_query":query.text,
        "lexical_query":app.config.retrieval.lexical.expanded_query(&query.text)?,
        "lexical_terms":app.config.retrieval.lexical.query_terms(&query.text)?,
        "embedding_query":format!("{}{}",app.config.retrieval.query_prefix,query.text),
        "require_semantic_match":app.config.retrieval.require_semantic_match,
        "required_identifiers":if app.config.retrieval.exact_identifiers {crate::runtime::rag::IdentifierConstrainedRetriever::query_identifiers(&query.text)} else {std::collections::BTreeSet::new()},
        "semantic_query":query.text,"binding":app.retriever.identity(),
        "rewrite":"host-configured exact aliases, one pass, no model call",
        "note":"configured lexical settings; a custom host retriever may use a different algorithm"})))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WebImport {
    id: String,
    title: String,
    url: String,
    expected_revision: Option<u64>,
}
async fn import_web(
    State(app): State<Arc<Application>>,
    Json(input): Json<WebImport>,
) -> ApiResult {
    let web = app
        .web
        .as_ref()
        .ok_or_else(|| config_error("web ingestion is not configured"))?;
    let document = web.fetch(&input.url, &input.id, &input.title).await?;
    let snapshot = rag::ingest(
        app.corpus.as_ref(),
        document,
        &WindowChunker::default(),
        input.expected_revision,
    )
    .await?;
    Ok(Json(
        json!({"revision":snapshot.revision,"documents":snapshot.documents.len(),"chunks":snapshot.chunks.len()}),
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PdfImport {
    id: String,
    title: String,
    filename: String,
    data_base64: String,
    expected_revision: Option<u64>,
}
async fn import_pdf(
    State(app): State<Arc<Application>>,
    Json(input): Json<PdfImport>,
) -> ApiResult {
    use base64::Engine;
    if input.filename.is_empty()
        || input.filename.len() > 512
        || input
            .filename
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\'))
    {
        return Err(config_error("PDF filename must be a basename").into());
    }
    let pdf = app
        .pdf
        .as_ref()
        .ok_or_else(|| config_error("PDF ingestion is not configured"))?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&input.data_base64)
        .map_err(|_| config_error("invalid PDF base64"))?;
    let document = pdf
        .load_bytes(
            bytes,
            &input.id,
            &input.title,
            &format!("upload:{}", input.filename),
        )
        .await?;
    let snapshot = rag::ingest(
        app.corpus.as_ref(),
        document,
        &WindowChunker::default(),
        input.expected_revision,
    )
    .await?;
    Ok(Json(
        json!({"revision":snapshot.revision,"documents":snapshot.documents.len(),"chunks":snapshot.chunks.len()}),
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WebQuery {
    query: String,
    count: usize,
}
async fn web_search(State(app): State<Arc<Application>>, Json(input): Json<WebQuery>) -> ApiResult {
    let search = app
        .search
        .as_ref()
        .ok_or_else(|| config_error("web search is not configured"))?;
    Ok(Json(
        json!({"results":search.search(&input.query,input.count).await?,"binding":search.identity(),"evidence":"Search snippets are unverified leads, not source evidence."}),
    ))
}
async fn research_capabilities(State(app): State<Arc<Application>>) -> ApiResult {
    Ok(Json(
        json!({"web":app.web.is_some(),"search":app.search.is_some(),"pdf":app.pdf.is_some(),"sandbox":app.config.sandbox.is_some(),"allowed_origins":app.config.research.web.as_ref().map(|web|&web.allowed_origins),"retrieval_binding":app.retriever.identity()}),
    ))
}
