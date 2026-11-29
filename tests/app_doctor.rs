#![cfg(feature = "app")]
use std::path::Path;
use std::process::Command;

use serde_json::{json, Value};
use taskloom::runtime::app::*;

fn cli(config: &Path, args: &[&str], key: Option<(&str, &str)>) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_taskloom"));
    command.arg("--config").arg(config).args(args);
    if let Some((name, value)) = key {
        command.env(name, value);
    }
    command.output().unwrap()
}
fn save(path: &Path, config: &AppConfig) {
    std::fs::write(path, serde_json::to_vec(config).unwrap()).unwrap();
}

#[test]
fn missing_local_credentials_and_program_are_actionable_without_requests_execution_or_writes() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.json");
    let name = format!("TASKLOOM_DOCTOR_MISSING_{}", std::process::id());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let config = AppConfig {
        state_dir: dir.path().to_path_buf(),
        provider: AppProvider::Openai {
            base_url: format!("http://{}/v1", listener.local_addr().unwrap()),
            key_env: name.clone(),
            namespace: "PRIVATE_PROVIDER_NAMESPACE".into(),
        },
        model: "PRIVATE_MODEL".into(),
        system: "PRIVATE_PROMPT".into(),
        limits: taskloom::runtime::RunLimits {
            max_cost_micros: Some(20),
            ..Default::default()
        },
        prices: vec![taskloom::gateway::ModelPrice {
            prefix: "PRIVATE_MODEL".into(),
            input_per_million: 1.0,
            output_per_million: 1.0,
        }],
        mcp_stdio: vec![AppMcpStdio {
            program: dir.path().join("PRIVATE_MISSING_PROGRAM"),
            args: vec!["PRIVATE_PROGRAM_ARGUMENT".into()],
            cwd: dir.path().to_path_buf(),
            environment: Default::default(),
            namespace: "private-process".into(),
            bindings: vec![],
        }],
        ..Default::default()
    };
    save(&config_path, &config);
    let output = Command::new(env!("CARGO_BIN_EXE_taskloom"))
        .arg("doctor")
        .arg(&config_path)
        .env_remove(&name)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["local_prerequisites"], "blocked");
    assert!(report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["subject"] == name && c["status"] == "blocked"));
    assert!(report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["subject"] == "mcp_stdio[0].program" && c["status"] == "blocked"));
    assert!(
        listener.accept().is_err(),
        "doctor must not contact even a loopback endpoint"
    );
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        1,
        "no state, locks or program output created"
    );
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(!text.contains("PRIVATE_"));
    assert!(report["execution_ready"].is_null());
    for field in [
        "network_requests",
        "model_dispatches",
        "tool_dispatches",
        "writes",
    ] {
        assert_eq!(report[field], 0);
    }
}

#[test]
fn credential_presence_is_not_remote_success_and_static_invalid_values_are_not_echoed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    let name = "TASKLOOM_DOCTOR_PRESENT_FIXTURE";
    let mut config = AppConfig {
        state_dir: dir.path().to_path_buf(),
        provider: AppProvider::Openai {
            base_url: "http://127.0.0.1:1/v1".into(),
            key_env: name.into(),
            namespace: "fixture".into(),
        },
        model: "fixture".into(),
        limits: taskloom::runtime::RunLimits {
            max_cost_micros: Some(1),
            ..Default::default()
        },
        prices: vec![taskloom::gateway::ModelPrice {
            prefix: "fixture".into(),
            input_per_million: 1.0,
            output_per_million: 1.0,
        }],
        ..Default::default()
    };
    save(&path, &config);
    let output = cli(&path, &["doctor"], Some((name, "PRIVATE_ACTUAL_KEY_VALUE")));
    assert!(output.status.success());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["local_prerequisites"], "unverified");
    assert!(report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["scope"] == "external" && c["status"] == "unverified"));
    assert!(!String::from_utf8(output.stdout)
        .unwrap()
        .contains("PRIVATE_ACTUAL_KEY_VALUE"));
    config.provider = AppProvider::Openai {
        base_url: "https://PRIVATE_USER:PRIVATE_PASSWORD@example.invalid/v1".into(),
        key_env: "PRIVATE_INVALID_KEY_VALUE_WITH_DASH-".into(),
        namespace: "fixture".into(),
    };
    save(&path, &config);
    let output = cli(&path, &["doctor"], None);
    assert!(!output.status.success());
    assert!(!String::from_utf8(output.stdout)
        .unwrap()
        .contains("PRIVATE_"));
    std::fs::write(&path, br#"{"PRIVATE_FIELD_WITH_TOKEN":"PRIVATE_VALUE"}"#).unwrap();
    let output = cli(&path, &["doctor"], None);
    assert!(!output.status.success());
    assert!(!String::from_utf8(output.stdout)
        .unwrap()
        .contains("PRIVATE_"));
}

#[test]
fn sdk_doctor_preserves_uncreated_state_and_exposes_missing_database_feature() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = AppConfig {
        state_dir: dir.path().join("must-not-create"),
        ..Default::default()
    };
    let report = local_doctor(&config);
    assert_eq!(report.local_prerequisites, DoctorStatus::Blocked);
    assert!(!config.state_dir.exists());
    #[cfg(not(feature = "database"))]
    {
        config.database = Some(AppDatabase {
            url_env: "PRIVATE_DB_ENV".into(),
            tenant: "test".into(),
            project: "test".into(),
            max_connections: 4,
            max_record_bytes: 1024,
            lease_ms: 10000,
        });
        assert!(local_doctor(&config)
            .checks
            .iter()
            .any(|c| c.code == "feature_missing" && c.subject == "database"));
    }
    let _ = &mut config;
}

#[test]
fn an_existing_configured_stdio_program_is_not_executed_with_positive_marker_control() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("must-not-exist-before-control.txt");
    #[cfg(windows)]
    let (program, args) = (
        std::path::PathBuf::from(std::env::var_os("COMSPEC").unwrap()),
        vec![
            "/C".to_string(),
            "echo test-owned-execution-control>must-not-exist-before-control.txt".to_string(),
        ],
    );
    #[cfg(not(windows))]
    let (program, args) = (
        std::path::PathBuf::from("/bin/sh"),
        vec![
            "-c".to_string(),
            "printf test-owned-execution-control > \"$1\"".into(),
            "doctor-control".into(),
            marker.to_str().unwrap().into(),
        ],
    );
    let config = AppConfig {
        state_dir: dir.path().to_path_buf(),
        mcp_stdio: vec![AppMcpStdio {
            program: program.clone(),
            args: args.clone(),
            cwd: dir.path().to_path_buf(),
            environment: Default::default(),
            namespace: "doctor-control".into(),
            bindings: vec![],
        }],
        ..Default::default()
    };
    let path = dir.path().join("config.json");
    save(&path, &config);
    let output = cli(&path, &["doctor"], None);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !marker.exists(),
        "doctor must not run even an existing explicitly configured tool program"
    );
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    assert!(Command::new(program)
        .args(args)
        .current_dir(dir.path())
        .status()
        .unwrap()
        .success());
    assert!(marker.exists(),"the exact test-owned executable/arguments must produce the marker when actually dispatched");
}

#[tokio::test]
async fn ordinary_run_diff_cli_reads_cold_states_without_model_secret_or_transcript_disclosure() {
    use futures_util::future::BoxFuture;
    use taskloom::runtime::*;
    struct Fixture;
    impl Model for Fixture {
        fn generate<'a>(
            &'a self,
            request: &'a ModelRequest,
            _: &'a RunBudget,
        ) -> BoxFuture<'a, Result<ModelOutput, RuntimeError>> {
            Box::pin(async move {
                Ok(ModelOutput {
                    model: request.model.clone(),
                    turn: AssistantTurn::text("PRIVATE_ANSWER"),
                })
            })
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let config = AppConfig {
        state_dir: dir.path().to_path_buf(),
        provider: AppProvider::Openai {
            base_url: "http://127.0.0.1:1/v1".into(),
            key_env: "TASKLOOM_DIFF_ABSENT_SECRET".into(),
            namespace: "PRIVATE_NAMESPACE".into(),
        },
        ..Default::default()
    };
    let path = dir.path().join("config.json");
    save(&path, &config);
    let store = FileRunStore::new(dir.path().join("runs"));
    let tools = ToolRegistry::new();
    let model = Fixture;
    let agent = AgentLoop::new(&model, &tools, "PRIVATE_MODEL");
    let durable = DurableAgent::new(&agent, &store);
    durable
        .start("left", vec![Message::user("PRIVATE_INPUT_LEFT")])
        .await
        .unwrap();
    durable
        .start("right", vec![Message::user("PRIVATE_INPUT_RIGHT")])
        .await
        .unwrap();
    let before = serde_json::to_vec(&store.inspect("left").await.unwrap()).unwrap();
    let output = cli(&path, &["run-diff", "left", "right"], None);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let diff: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(diff["first_message_difference"], 0);
    assert!(diff["changed_fields"]
        .as_array()
        .unwrap()
        .contains(&json!("initial_input_sha256")));
    assert!(!String::from_utf8(output.stdout)
        .unwrap()
        .contains("PRIVATE_"));
    assert_eq!(
        before,
        serde_json::to_vec(&store.inspect("left").await.unwrap()).unwrap()
    );
}
