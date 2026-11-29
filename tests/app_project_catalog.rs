#![cfg(all(feature = "app", feature = "database"))]
use serde_json::{json, Value};
use std::{path::Path, time::Duration};
use taskloom::runtime::{
    app::{multiuser::ProjectApplication, project_catalog, *},
    database::*,
};

async fn controls(db: &SqlDatabase, root: &Path, url: String) {
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let variable = format!("TASKLOOM_CATALOG_TEST_{}", suffix);
    std::env::set_var(&variable, url);
    let a = format!("a-{suffix}");
    let b = format!("b-{suffix}");
    let user_id = format!("reader-{suffix}");
    let identities = db.identities();
    let mut user = ServiceUser {
        id: user_id.clone(),
        enabled: true,
        memberships: vec![
            ProjectMembership {
                tenant: "catalog".into(),
                project: a.clone(),
                role: ProjectRole::Reader,
            },
            ProjectMembership {
                tenant: "catalog".into(),
                project: format!("not-registered-{suffix}"),
                role: ProjectRole::Operator,
            },
        ],
    };
    identities
        .put_user(
            user.clone(),
            identities.snapshot().await.unwrap().revision,
            "test-bootstrap",
        )
        .await
        .unwrap();
    let token = identities
        .issue_token(&user_id, Duration::from_secs(60), "test-bootstrap")
        .await
        .unwrap();
    let mut apps = Vec::new();
    let mut projects = Vec::new();
    for project in [&a, &b] {
        let app = Application::open(AppConfig {
            state_dir: root.join(project),
            database: Some(AppDatabase {
                url_env: variable.clone(),
                tenant: "catalog".into(),
                project: project.clone(),
                max_connections: 4,
                max_record_bytes: 64 * 1024 * 1024,
                lease_ms: 1000,
            }),
            ..Default::default()
        })
        .await
        .unwrap();
        app.configure_queue(
            Some(QueueLimits {
                max_open_jobs: 8,
                max_running: 2,
            }),
            0,
            "host",
            "PRIVATE_QUOTA_NOTE",
        )
        .await
        .unwrap();
        app.enqueue_task(
            queue::QueuedTask::Run {
                id: "pending-one".into(),
                prompt: "PRIVATE_PROMPT_SENTINEL".into(),
            },
            "PRIVATE_ACTOR",
        )
        .await
        .unwrap();
        projects.push(ProjectApplication {
            tenant: "catalog".into(),
            project: project.clone(),
            application: app.clone(),
        });
        apps.push(app);
    }
    let router = project_catalog::router(
        identities.clone(),
        &projects,
        #[cfg(feature = "oidc")]
        None,
    )
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    assert_eq!(
        client
            .get(format!("{base}/api/projects"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let read = |route: &str| {
        client
            .get(format!("{base}{route}"))
            .bearer_auth(token.bearer.as_str())
    };
    let response = read("/api/projects").send().await.unwrap();
    assert_eq!(response.headers()["cache-control"], "no-store");
    let result: Value = response.json().await.unwrap();
    assert_eq!(result["projects"].as_array().unwrap().len(), 1);
    assert_eq!(result["projects"][0]["project"], a);
    assert_eq!(result["projects"][0]["role"], "reader");
    assert!(result["projects"][0].get("operations").is_none());
    let result: Value = read("/api/projects/overview")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(result["projects"][0]["operations_available"], true);
    assert_eq!(result["projects"][0]["operations"]["jobs"], 1);
    assert_eq!(result["projects"][0]["operations"]["open"], 1);
    assert_eq!(result["consistent_cross_project_snapshot"], false);
    let serialized = result.to_string();
    for private in [
        "PRIVATE_PROMPT_SENTINEL",
        "PRIVATE_ACTOR",
        "PRIVATE_QUOTA_NOTE",
        &variable,
        &b,
        &user_id,
    ] {
        assert!(!serialized.contains(private));
    }
    assert!(!serialized.contains(token.bearer.as_str()));
    assert_eq!(
        client
            .post(format!("{base}/api/projects"))
            .bearer_auth(token.bearer.as_str())
            .json(&json!({"role":"operator"}))
            .send()
            .await
            .unwrap()
            .status(),
        405
    );
    assert_eq!(read("/").send().await.unwrap().status(), 404);
    // A role in A never exposes B. Adding/removing a real SQL membership is
    // reflected on the next request without rebuilding the router.
    user.memberships.push(ProjectMembership {
        tenant: "catalog".into(),
        project: b.clone(),
        role: ProjectRole::Approver,
    });
    identities
        .put_user(
            user.clone(),
            identities.snapshot().await.unwrap().revision,
            "test-bootstrap",
        )
        .await
        .unwrap();
    let result: Value = read("/api/projects")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(result["projects"].as_array().unwrap().len(), 2);
    user.memberships.clear();
    identities
        .put_user(
            user.clone(),
            identities.snapshot().await.unwrap().revision,
            "test-bootstrap",
        )
        .await
        .unwrap();
    let result: Value = read("/api/projects/overview")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(result["projects"].as_array().unwrap().is_empty());
    identities
        .revoke_token(&token.id, "test-bootstrap")
        .await
        .unwrap();
    assert_eq!(read("/api/projects").send().await.unwrap().status(), 401);
    server.abort();
    for app in apps {
        app.shutdown(Duration::from_secs(2)).await.unwrap();
    }
    std::env::remove_var(variable);
}

#[tokio::test]
async fn sqlite_catalog_scope_live_membership_revocation_and_no_dispatch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.sqlite");
    let db = SqlDatabase::sqlite(&path, DatabaseOptions::default())
        .await
        .unwrap();
    db.migrate().await.unwrap();
    controls(&db, dir.path(), SqlDatabase::sqlite_url(path).unwrap()).await;
    db.close().await;
}

#[tokio::test]
#[ignore = "requires explicit TASKLOOM_TEST_DATABASE_URL; uses isolated namespace"]
async fn postgres_catalog_scope_live_membership_revocation_and_no_dispatch() {
    let url = std::env::var("TASKLOOM_TEST_DATABASE_URL").expect("explicit test database required");
    let dir = tempfile::tempdir().unwrap();
    let db = SqlDatabase::connect(&url, DatabaseOptions::default())
        .await
        .unwrap();
    db.migrate().await.unwrap();
    controls(&db, dir.path(), url).await;
    db.close().await;
}
