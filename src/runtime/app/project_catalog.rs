//! Read-only host catalog. Registration is not a grant or global admin role.
use super::{multiuser::ProjectApplication, operations, Application};
use crate::runtime::{database::*, RuntimeError};
use axum::{
    extract::State,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde::Serialize;
use std::{collections::BTreeSet, sync::Arc, time::Duration};

#[derive(Clone)]
struct Project {
    tenant: String,
    project: String,
    namespace: DatabaseNamespace,
    application: Arc<Application>,
}
#[derive(Clone)]
struct Catalog {
    identities: SqlIdentityStore,
    projects: Vec<Project>,
    #[cfg(feature = "oidc")]
    oidc: Option<Arc<super::oidc::OidcVerifier>>,
}
#[derive(Serialize)]
struct Entry {
    tenant: String,
    project: String,
    role: ProjectRole,
    api_base: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    operations: Option<operations::OperationsSnapshot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    operations_available: Option<bool>,
}

/// Explicitly mount a bounded read-only catalog beside project routers. Every
/// request checks the caller's live SQL identity and each registered scope.
/// No users, configuration paths, credentials, prompts or private history leave
/// this boundary. Mutations continue through the existing project APIs.
pub fn router(
    identities: SqlIdentityStore,
    projects: &[ProjectApplication],
    #[cfg(feature = "oidc")] oidc: Option<Arc<super::oidc::OidcVerifier>>,
) -> Result<Router, RuntimeError> {
    if projects.is_empty() || projects.len() > 64 {
        return Err(RuntimeError::Configuration(
            "catalog requires 1..64 registered projects".into(),
        ));
    }
    let mut seen = BTreeSet::new();
    let mut registered = Vec::new();
    for project in projects {
        let namespace = DatabaseNamespace::new(&project.tenant, &project.project)?;
        if [&project.tenant, &project.project]
            .iter()
            .any(|part| matches!(part.as_str(), "." | ".."))
            || !seen.insert((project.tenant.clone(), project.project.clone()))
            || project
                .application
                .config
                .database
                .as_ref()
                .is_some_and(|database| {
                    database.tenant != project.tenant || database.project != project.project
                })
        {
            return Err(RuntimeError::Configuration(
                "catalog project registration differs".into(),
            ));
        }
        registered.push(Project {
            tenant: project.tenant.clone(),
            project: project.project.clone(),
            namespace,
            application: Arc::clone(&project.application),
        });
    }
    Ok(Router::new()
        .route("/api/projects", get(list))
        .route("/api/projects/overview", get(overview))
        .with_state(Catalog {
            identities,
            projects: registered,
            #[cfg(feature = "oidc")]
            oidc,
        }))
}
fn failure(status: StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({"error": message}))).into_response()
}
async fn actor(catalog: &Catalog, headers: &HeaderMap) -> Result<AuthenticatedActor, RuntimeError> {
    let values = headers.get_all(header::AUTHORIZATION);
    if values.iter().count() != 1 {
        return Err(RuntimeError::Permission(
            "valid service bearer required".into(),
        ));
    }
    let bearer = values
        .iter()
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .ok_or_else(|| RuntimeError::Permission("valid service bearer required".into()))?;
    #[cfg(feature = "oidc")]
    if let Some(verifier) = &catalog.oidc {
        if !bearer.starts_with("tlm_") {
            return verifier.authenticate(&catalog.identities, bearer).await;
        }
    }
    catalog.identities.authenticate(bearer).await
}
async fn list(State(catalog): State<Catalog>, headers: HeaderMap) -> Response {
    read(catalog, headers, false).await
}
async fn overview(State(catalog): State<Catalog>, headers: HeaderMap) -> Response {
    read(catalog, headers, true).await
}
async fn read(catalog: Catalog, headers: HeaderMap, include_operations: bool) -> Response {
    let result = tokio::time::timeout(Duration::from_secs(30), async {
        let caller = actor(&catalog, &headers).await?;
        let mut entries = Vec::new();
        for project in &catalog.projects {
            let role = match catalog
                .identities
                .authorize(&caller, &project.namespace, ProjectPermission::Read)
                .await
            {
                Ok(role) => role,
                Err(RuntimeError::Permission(_)) => continue,
                Err(error) => return Err(error),
            };
            let snapshot = if include_operations {
                Some(
                    tokio::time::timeout(
                        Duration::from_secs(3),
                        operations::snapshot(&project.application),
                    )
                    .await,
                )
            } else {
                None
            };
            let operations = match snapshot {
                Some(Ok(Ok(value))) => Some(value),
                _ => None,
            };
            entries.push((
                project,
                Entry {
                    tenant: project.tenant.clone(),
                    project: project.project.clone(),
                    role,
                    api_base: format!(
                        "/tenants/{}/projects/{}/api",
                        project.tenant, project.project
                    ),
                    operations_available: include_operations.then_some(operations.is_some()),
                    operations,
                },
            ));
        }
        // Recheck identity after all potentially slow reads and recheck each
        // membership before publishing. These are separate bounded snapshots,
        // not a claim of atomic cross-project or cross-record consistency.
        let caller = actor(&catalog, &headers).await?;
        let mut visible = Vec::new();
        for (project, mut entry) in entries {
            match catalog
                .identities
                .authorize(&caller, &project.namespace, ProjectPermission::Read)
                .await
            {
                Ok(role) => {
                    entry.role = role;
                    visible.push(entry);
                }
                Err(RuntimeError::Permission(_)) => (),
                Err(error) => return Err(error),
            }
        }
        Ok::<_, RuntimeError>(Json(
            serde_json::json!({"version":1,"projects":visible,"registered_project_limit":64,
            "consistent_cross_project_snapshot":false,"model_or_service_dispatched":false}),
        ))
    })
    .await;
    match result {
        Ok(Ok(body)) => ([(header::CACHE_CONTROL, "no-store")], body).into_response(),
        Ok(Err(RuntimeError::Permission(_))) => {
            failure(StatusCode::UNAUTHORIZED, "valid service bearer required")
        }
        _ => failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "project catalog unavailable",
        ),
    }
}
