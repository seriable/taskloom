//! Read-only local prerequisites. Never constructs a model/tool/store client,
//! starts a program, reads credential files, writes state or contacts a service.
use std::path::Path;

use serde::Serialize;

use super::{preview_configuration, AppConfig, AppProvider, RetrievalMode};
use crate::runtime::state::fingerprint;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DoctorScope {
    Static,
    Local,
    External,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DoctorStatus {
    Passed,
    Blocked,
    Unverified,
}

#[derive(Debug, Serialize)]
pub struct DoctorCheck {
    pub scope: DoctorScope,
    /// Fixed code and configuration field (or validated environment name),
    /// never a configured path, endpoint, value or content-derived error.
    pub code: String,
    pub subject: String,
    pub status: DoctorStatus,
    pub action: String,
}

#[derive(Debug, Serialize)]
pub struct DoctorReport {
    pub version: u32,
    pub configuration_sha256: Option<String>,
    pub local_prerequisites: DoctorStatus,
    /// Intentionally unknown: metadata/credential presence is not a successful
    /// startup, authenticated remote connection or real model capability test.
    pub execution_ready: Option<bool>,
    pub checks: Vec<DoctorCheck>,
    pub network_requests: u64,
    pub model_dispatches: u64,
    pub tool_dispatches: u64,
    pub writes: u64,
}
impl DoctorReport {
    fn new() -> Self {
        Self {
            version: 1,
            configuration_sha256: None,
            local_prerequisites: DoctorStatus::Unverified,
            execution_ready: None,
            checks: vec![],
            network_requests: 0,
            model_dispatches: 0,
            tool_dispatches: 0,
            writes: 0,
        }
    }
    fn check(
        &mut self,
        scope: DoctorScope,
        code: &str,
        subject: &str,
        status: DoctorStatus,
        action: &str,
    ) {
        self.checks.push(DoctorCheck {
            scope,
            code: code.into(),
            subject: subject.into(),
            status,
            action: action.into(),
        });
    }
    fn finish(mut self) -> Self {
        self.local_prerequisites = if self
            .checks
            .iter()
            .any(|c| c.scope != DoctorScope::External && c.status == DoctorStatus::Blocked)
        {
            DoctorStatus::Blocked
        } else if self
            .checks
            .iter()
            .any(|c| c.scope != DoctorScope::External && c.status == DoctorStatus::Unverified)
        {
            DoctorStatus::Unverified
        } else {
            DoctorStatus::Passed
        };
        self
    }
    pub(super) fn unreadable_configuration() -> Self {
        let mut report = Self::new();
        report.check(DoctorScope::Static, "configuration_unreadable", "configuration", DoctorStatus::Blocked,
            "Provide a readable UTF-8 JSON configuration of at most 1 MiB with supported fields; no configuration content is echoed here.");
        report.finish()
    }
}

fn path_check(
    report: &mut DoctorReport,
    path: &Path,
    field: &str,
    directory: bool,
    executable: bool,
) {
    let status = match std::fs::metadata(path) {
        Ok(metadata)
            if if directory {
                metadata.is_dir()
            } else {
                metadata.is_file()
            } =>
        {
            #[cfg(unix)]
            if executable {
                use std::os::unix::fs::PermissionsExt;
                if metadata.permissions().mode() & 0o111 == 0 {
                    report.check(DoctorScope::Local, "executable_not_permitted", field, DoctorStatus::Blocked,
                        "Install the explicitly configured trusted executable and grant its intended execute permission; doctor never runs it.");
                    return;
                }
            }
            let _ = executable;
            DoctorStatus::Passed
        }
        _ => DoctorStatus::Blocked,
    };
    report.check(DoctorScope::Local, if directory { "directory_presence" } else { "regular_file_presence" }, field, status,
        if directory { "Create/review the configured directory explicitly and rerun doctor. Directory presence does not prove write permissions or storage durability." }
        else { "Install/review the regular file at the configured field and rerun doctor. Presence does not prove authenticity, format, version or runtime compatibility." });
}

/// Inspect only host-specified local prerequisites. `config-check` remains the
/// pure static proposal review. Remote/credential validity stays unverified;
/// successful local checks grant no capability and never activate this config.
pub fn local_doctor(config: &AppConfig) -> DoctorReport {
    let mut report = DoctorReport::new();
    report.configuration_sha256 = fingerprint(config).ok();
    let preview = match preview_configuration(config.clone()) {
        Ok(preview) => preview,
        Err(_) => {
            if config.database.is_some() && !cfg!(feature = "database") {
                report.check(DoctorScope::Static, "feature_missing", "database", DoctorStatus::Blocked,
                    "Rebuild the reviewed CLI with --features app,database before using SQL persistence.");
            }
            if config.skill_registry.is_some() && !cfg!(feature = "skill-registry") {
                report.check(DoctorScope::Static, "feature_missing", "skill-registry", DoctorStatus::Blocked,
                    "Rebuild the reviewed CLI with --features app,skill-registry before using a signed skill registry.");
            }
            report.check(DoctorScope::Static, "configuration_invalid", "configuration", DoctorStatus::Blocked,
                "Use config-check FILE to review the invalid field, declared capabilities and required feature/price/cap constraints; no configured content is echoed by doctor.");
            return report.finish();
        }
    };
    report.check(DoctorScope::Static, "configuration_valid", "configuration", DoctorStatus::Passed,
        "Static declarations are valid. This does not activate grants, validate state, or prove a service is reachable.");
    for name in preview.credential_names {
        let present = std::env::var(&name).is_ok_and(|value| !value.trim().is_empty());
        report.check(DoctorScope::Local, "credential_environment_present", &name,
            if present { DoctorStatus::Passed } else { DoctorStatus::Blocked },
            "Set the named environment variable in this host process; never paste its value into logs or doctor output. Presence does not validate its contents or remote permissions.");
    }
    path_check(&mut report, &config.state_dir, "state_dir", true, false);
    if let Some(pdf) = &config.research.pdf {
        path_check(
            &mut report,
            &pdf.executable,
            "research.pdf.executable",
            false,
            true,
        );
    }
    if let Some(sandbox) = &config.sandbox {
        path_check(
            &mut report,
            &sandbox.executable,
            "sandbox.executable",
            false,
            true,
        );
        report.check(DoctorScope::External, "sandbox_engine_image_unverified", "sandbox", DoctorStatus::Unverified,
            "Explicitly validate the configured Linux engine and audited image in a separate authorized sandbox test. Doctor does not run Docker or inspect its socket.");
    }
    for (index, process) in config.mcp_stdio.iter().enumerate() {
        path_check(
            &mut report,
            &process.program,
            &format!("mcp_stdio[{index}].program"),
            false,
            true,
        );
        path_check(
            &mut report,
            &process.cwd,
            &format!("mcp_stdio[{index}].cwd"),
            true,
            false,
        );
    }
    if config.database.is_some() {
        report.check(DoctorScope::External, "database_schema_identity_unverified", "database", DoctorStatus::Unverified,
            "Use the explicit cold service-check/readiness operation to verify the host-granted database schema, dataset and queue binding; doctor does not connect or migrate.");
    } else if config.retrieval.mode == RetrievalMode::Hybrid {
        path_check(
            &mut report,
            &config.state_dir.join("retrieval/index.json"),
            "retrieval.index_file",
            false,
            false,
        );
        report.check(DoctorScope::Local, "index_content_binding_unverified", "retrieval", DoctorStatus::Unverified,
            "Inspect index-status and the exact corpus/model/generation binding separately. File presence alone does not validate index contents; doctor never embeds or builds.");
    }
    if !config.skills.is_empty() || config.skill_registry.is_some() {
        report.check(DoctorScope::Local, "installed_skill_trust_unverified", "skills", DoctorStatus::Unverified,
            "Use cold skill-inspect and skill-registry inspection for the configured exact pins/trust. Doctor does not load, install, execute or grant a skill.");
    }
    if !matches!(config.provider, AppProvider::Offline)
        || config.retrieval.embedding.is_some()
        || !config.mcp.is_empty()
        || !config.mcp_stdio.is_empty()
        || config.research.search.is_some()
        || config.research.web.is_some()
        || config.retrieval.http_rerank.is_some()
    {
        report.check(DoctorScope::External, "configured_services_unverified", "services", DoctorStatus::Unverified,
            "Validate each configured provider/model/tool endpoint and exact parameters in a separate explicitly authorized integration test; doctor sends no request and starts no process.");
    }
    if matches!(&config.provider, AppProvider::Native { options, .. } if options.cloud_auth()) {
        report.check(DoctorScope::Local, "cloud_identity_sources_unverified", "provider.options.credentials", DoctorStatus::Unverified,
            "Review the exact configured credential files, caches, subject tokens and account binding separately; doctor checks only declared environment presence and never reads credential contents or refreshes a token.");
    }
    report.check(DoctorScope::Local, "filesystem_runtime_access_unverified", "state_dir", DoctorStatus::Unverified,
        "A separate explicit startup must verify filesystem access, locks, durable state and executable compatibility. Doctor performs metadata checks without writes or execution.");
    report.finish()
}
