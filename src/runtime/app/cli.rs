//! CLI entry point, also used by the packaged `taskloom` binary.
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use super::super::rag::{
    self, CorpusStore, DocumentLoader, RetrievalQuery, TextLoader, WindowChunker,
};
use super::super::{ApprovalDecision, RecoveryDecision, RunStatus, RuntimeError};
use super::{AppConfig, Application};
use serde::Serialize;

const HELP: &str = "taskloom [--config FILE] COMMAND\n\
  new DIR --template NAME --taskloom-path SOURCE_DIR  create research/knowledge/approval/business project\n\
  cassette-inspect FILE | cassette-diff LEFT RIGHT    private artifact hashes/counts only\n\
  cassette-replay/resume FILE NEW_ID SOURCE_SHA PROVIDER_SHA  boundary replay; no real dispatch\n\
  cassette-approve FILE NEW_ID SOURCE_SHA PROVIDER_SHA TICKET ACTOR NOTE  fresh replay approval\n\
  cassette-branch-plan FILE NEW_ID SOURCE_SHA INPUT.json  fresh input plan, no inherited grants\n\
  init FILE                         write offline configuration (create only)\n\
  config-check FILE                 review proposed configuration without services/secrets\n\
  doctor [FILE]                     read-only local prerequisites; no requests, programs or writes\n\
  database-migrate                  explicitly migrate configured SQL schema/dataset identity\n\
  queue | queue-inspect ID           cold SQL queue policy/list or job inspection\n\
  queue-configure LIMITS_OR_NULL.json REV ACTOR NOTE   explicit local queue administration\n\
  queue-submit TASK.json ACTOR       persist a task for a separate worker\n\
  queue-resume ID REV ACTOR NOTE     explicitly resume an inactive queue job\n\
  queue-control ID REV pause|cancel|abandon ACTOR NOTE   persist a scoped control request\n\
  worker-once NAME | worker NAME     execute one attempt / poll the SQL queue\n\
  serve [127.0.0.1:8080]             API/UI; TASKLOOM_API_TOKEN required\n\
  service-serve HOST.json            SQL project API behind an explicit TLS proxy\n\
  service-check HOST.json            cold schema/queue readiness; no model dispatch\n\
  health-check URL                   loopback /health/live or /health/ready probe\n\
  run ID PROMPT                     create and execute a durable run\n\
  resume ID                         resume a persisted run\n\
  inspect ID | events ID | list      read persisted state without dispatch\n\
  run-diff LEFT_ID RIGHT_ID          compare saved run status/stages/costs and content hashes\n\
  approve ID TICKET ACTOR NOTE       record approval, then explicitly resume\n\
  reject ID TICKET ACTOR NOTE        record rejection\n\
  cancel ID ACTOR NOTE               cancel an unowned persisted run\n\
  reconcile ID CALL DECISION.json    record observed tool outcome\n\
  report ID                         verify saved cited report\n\
  diagnostics KIND ID               inspect run/workflow/session trace, no network\n\
  trace-export KIND ID REV_KEY BIND  explicitly export reviewed revisions/destination\n\
  import ID TITLE FILE               import UTF-8 text/Markdown\n\
  ingest-office PATH ID TITLE FORMAT  bounded local docx/xlsx/pptx import (office feature)\n\
  import-pdf ID TITLE FILE           import PDF using configured pdftotext\n\
  import-web ID TITLE URL            ingest a host-granted webpage\n\
  web-search QUERY                   query configured Brave-compatible search\n\
  knowledge | search QUERY          inspect/query local corpus\n\
  memory | memory-recall QUERY      export scoped memory / bounded recall (no model call)\n\
  memory-review FILE.json           review a candidate, explicit revision and replacement\n\
  memory-edit FILE.json             edit active memory with operator provenance\n\
  memory-forget FILE.json           erase all versions of a memory slot\n\
  memory-extract FILE.json          explicit metered extraction from a closed session turn\n\
  skills                            inspect installed/retired package catalog\n\
  skill-install FILE.tar REV         install inert bounded USTAR package (no hooks/services)\n\
  skill-inspect PIN.json             inspect an exact content-addressed package\n\
  skill-retire PIN.json REV          retire package; retain content for explicit recovery\n\
  skill-registry                    inspect explicit signed registry ledger\n\
  skill-registry-trust TRUST.json REV   advance host trust with exact registry revision\n\
  skill-registry-install DIR META ARCH REG_REV CAT_REV   signed inert install via configured store\n\
  index-status                      inspect index/config/embedding spending\n\
  index-build REV BINDING            explicit full build/update; may incur embedding charges\n\
  index-update REV BINDING           reuse exact chunks from saved corpus/index generation\n\
  index-migrate-generation REV BINDING  zero-model explicit storage migration\n\
  sources-sync MANIFEST              sync exact host-granted local sources once\n\
  sources-watch MANIFEST TICKS MS    bounded sync loop; stops on every error\n\
  sources-status                    cold source authorization journal binding/revision\n\
  sources-migrate PLAN              explicit reviewed grant migration; retains revoked documents\n\
  pgvector-bootstrap | pgvector-status  explicit remote schema/inspection\n\
  index-publish-pgvector PLAN        publish exact host plan (database feature)\n\
  index-reconcile-pgvector PLAN      reconcile original unknown commit\n\
  pgvector-ann-status               inspect current generation ANN catalog\n\
  pgvector-ann-inspect PLAN          inspect an exact ANN index plan\n\
  pgvector-ann-manage CHANGE         explicit create/drop with exact CAS\n\
  pgvector-ann-reconcile CHANGE      inspect original unknown DDL witness\n\
  index-update-abandon REV INTENT NOTE  retain unknown spending and explicitly discard adoption\n\
  index-publish-qdrant REV RETRIEVAL_BIND INDEX_BIND  explicit host-only vector publication (qdrant feature)\n\
  benchmark SUITE OUT MAX_MICROS    execute a fresh task-evaluation campaign\n\
Use API/UI to pause or cancel work owned by the running server.\n";
pub async fn run(
    arguments: impl IntoIterator<Item = String>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut args = arguments.into_iter().collect::<Vec<_>>();
    if args.is_empty() || args[0] == "--help" || args[0] == "-h" {
        print!("{HELP}");
        return Ok(());
    }
    if args[0] == "--version" {
        println!("taskloom {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if args[0] == "new" {
        return super::scaffold::create(&args);
    }
    let config_path = if args[0] == "--config" {
        if args.len() < 3 {
            return Err(HELP.into());
        }
        let path = PathBuf::from(args.remove(1));
        args.remove(0);
        path
    } else {
        PathBuf::from("taskloom.json")
    };
    if super::cassette::command(&args, None).await? {
        return Ok(());
    }
    #[cfg(feature = "database")]
    if Box::pin(super::host::command(&args)).await? {
        return Ok(());
    }
    if args[0] == "init" {
        if args.len() != 2 {
            return Err(HELP.into());
        }
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&args[1])?;
        file.write_all(&serde_json::to_vec_pretty(&AppConfig::default())?)?;
        println!("Created {}", args[1]);
        return Ok(());
    }
    if args[0] == "config-check" {
        if args.len() != 2 {
            return Err(HELP.into());
        }
        let proposed = AppConfig::load(&PathBuf::from(&args[1])).await?;
        output(&super::preview_configuration(proposed)?)?;
        return Ok(());
    }
    if args[0] == "ingest-office" && !cfg!(feature = "office") {
        return Err("Office ingestion requires the office feature".into());
    }
    if args[0] == "doctor" {
        if args.len() > 2 {
            return Err(HELP.into());
        }
        let path = if args.len() == 2 {
            PathBuf::from(&args[1])
        } else {
            config_path
        };
        let report = match AppConfig::load_unvalidated(&path).await {
            Ok(config) => super::local_doctor(&config),
            Err(_) => super::DoctorReport::unreadable_configuration(),
        };
        output(&report)?;
        if report.local_prerequisites == super::DoctorStatus::Blocked {
            return Err("doctor found blocked prerequisites; follow the structured actions and rerun; no model/tool dispatch occurred".into());
        }
        return Ok(());
    }
    let config = AppConfig::load(&config_path).await?;
    if args[0] == "database-migrate" {
        if args.len() != 1 {
            return Err(HELP.into());
        }
        let database = config
            .database
            .as_ref()
            .ok_or("SQL database configuration is required")?;
        let identity = database.migrate().await?;
        #[cfg(feature = "database")]
        let schema_version = crate::runtime::database::DATABASE_SCHEMA_VERSION;
        #[cfg(not(feature = "database"))]
        let schema_version = 0; // migrate above refuses without the feature
        output(
            &serde_json::json!({"schema_version":schema_version,"dataset_identity":identity,"tenant":database.tenant,"project":database.project,"migration_applied":true}),
        )?;
        return Ok(());
    }
    if args[0] == "benchmark" {
        if args.len() != 4 {
            return Err(HELP.into());
        }
        let suite_path = PathBuf::from(&args[1]);
        let bytes = super::super::store::blocking(move || {
            use std::io::Read;
            let file = std::fs::File::open(suite_path).map_err(super::super::store::storage)?;
            let mut bytes = Vec::new();
            file.take(16 * 1024 * 1024 + 1)
                .read_to_end(&mut bytes)
                .map_err(super::super::store::storage)?;
            if bytes.len() > 16 * 1024 * 1024 {
                return Err(super::config::config_error("suite exceeds 16 MiB"));
            }
            Ok(bytes)
        })
        .await?;
        let suite: super::super::benchmark::BenchmarkSuite = serde_json::from_slice(&bytes)?;
        suite.validate()?;
        let total = args[3].parse::<u64>()?;
        let kind = if matches!(&config.provider, super::AppProvider::Offline) {
            super::super::benchmark::ExecutionKind::OfflineDemo
        } else {
            super::super::benchmark::ExecutionKind::ConfiguredProvider
        };
        let model = config.model()?;
        let evaluation = super::super::benchmark::BenchmarkConfig {
            origin: super::super::benchmark::BenchmarkOrigin {
                kind,
                model: config.model.clone(),
                configuration_fingerprint: config.label()?,
            },
            limits: config.limits.clone(),
            context: Some(config.context.clone()),
            output_tokens: config.output_tokens,
            max_total_cost_micros: Some(total),
        };
        let report = super::super::benchmark::BenchmarkRunner::new(model.as_ref(), evaluation)
            .run(&suite, &args[2])
            .await?;
        output(&report)?;
        if report.passed != report.requested {
            return Err(format!(
                "benchmark: {} passed, {} failed, {} not run; report saved",
                report.passed, report.failed, report.not_run
            )
            .into());
        }
        return Ok(());
    }
    // Inspection/import do not initialize a model or contact MCP services.
    #[cfg(feature = "database")]
    if matches!(
        args[0].as_str(),
        "pgvector-bootstrap"
            | "pgvector-status"
            | "index-publish-pgvector"
            | "index-reconcile-pgvector"
            | "pgvector-ann-status"
            | "pgvector-ann-inspect"
            | "pgvector-ann-manage"
            | "pgvector-ann-reconcile"
    ) {
        let value = match args[0].as_str() {
            "pgvector-bootstrap" if args.len() == 1 => {
                super::retrieval::pgvector_bootstrap(&config).await?
            }
            "pgvector-status" if args.len() == 1 => {
                super::retrieval::pgvector_status(&config).await?
            }
            "pgvector-ann-status" if args.len() == 1 => {
                super::retrieval::pgvector_ann_status(&config).await?
            }
            "pgvector-ann-inspect" if args.len() == 2 => {
                let plan: super::super::rag::PgvectorAnnPlan = decision_file(&args[1]).await?;
                super::retrieval::pgvector_ann_inspect(&config, &plan).await?
            }
            "pgvector-ann-manage" | "pgvector-ann-reconcile" if args.len() == 2 => {
                let change: super::super::rag::PgvectorAnnChange = decision_file(&args[1]).await?;
                if args[0] == "pgvector-ann-manage" {
                    super::retrieval::manage_pgvector_ann(&config, &change).await?
                } else {
                    super::retrieval::reconcile_pgvector_ann(&config, &change).await?
                }
            }
            "index-publish-pgvector" | "index-reconcile-pgvector" if args.len() == 2 => {
                let plan: super::retrieval::PgvectorPublicationPlan =
                    decision_file(&args[1]).await?;
                if args[0] == "index-publish-pgvector" {
                    super::retrieval::publish_pgvector(&config, &plan).await?
                } else {
                    super::retrieval::reconcile_pgvector(&config, &plan).await?
                }
            }
            _ => return Err(HELP.into()),
        };
        output(&value)?;
        return Ok(());
    }
    if args[0] == "sources-status" && args.len() == 1 {
        output(&super::retrieval::source_sync_status(&config).await?)?;
        return Ok(());
    }
    if args[0] == "sources-migrate" && args.len() == 2 {
        let plan: super::retrieval::SourceAuthorizationPlan = decision_file(&args[1]).await?;
        output(&super::retrieval::migrate_source_authorization(&config, &plan).await?)?;
        return Ok(());
    }
    if matches!(args[0].as_str(), "sources-sync" | "sources-watch") {
        let (ticks, interval) = match args[0].as_str() {
            "sources-sync" if args.len() == 2 => (1u32, 0u64),
            "sources-watch" if args.len() == 4 => {
                let ticks: u32 = args[2].parse()?;
                let interval: u64 = args[3].parse()?;
                if !(1..=10_000).contains(&ticks) || !(1000..=3_600_000).contains(&interval) {
                    return Err("source watch requires1..10000 ticks and1000..3600000ms".into());
                }
                (ticks, interval)
            }
            _ => return Err(HELP.into()),
        };
        // Freeze host grants once; content never supplies paths or permissions.
        let manifest: super::retrieval::SourceSyncManifest = decision_file(&args[1]).await?;
        manifest.validate()?;
        for tick in 0..ticks {
            if tick > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(interval)).await;
            }
            output(&super::retrieval::sync_sources(&config, &manifest).await?)?;
        }
        return Ok(());
    }
    let stores = super::AppStores::open(&config).await?;
    if args[0] == "run-diff" {
        use super::super::RunStore;
        let result = async {
            if args.len() != 3 {
                return Err(HELP.into());
            }
            super::valid_read_id(&args[1])?;
            super::valid_read_id(&args[2])?;
            let left = stores
                .runs
                .inspect(&args[1])
                .await?
                .ok_or("left run not found; use list/inspect in this configured scope")?;
            let right = stores
                .runs
                .inspect(&args[2])
                .await?
                .ok_or("right run not found; use list/inspect in this configured scope")?;
            output(&super::super::observability::compare_runs(&left, &right)?)?;
            Ok::<_, Box<dyn std::error::Error>>(())
        }
        .await;
        stores.close().await;
        return result;
    }
    if super::cassette::command(&args, Some(&stores.runs)).await? {
        return Ok(());
    }
    if args[0].starts_with("skill-registry") {
        #[cfg(feature = "skill-registry")]
        let result = async {
            use crate::runtime::skills::*;
            let root = config
                .skill_registry
                .as_ref()
                .ok_or("signed registry ledger is not configured")?;
            let registry = FileSkillRegistry::new(root.clone())?;
            match args[0].as_str() {
                "skill-registry" if args.len() == 1 => output(&registry.snapshot().await?)?,
                "skill-registry-trust" if args.len() == 3 => {
                    let trust: SkillRegistryTrust = decision_file(&args[1]).await?;
                    output(&registry.set_trust(trust, args[2].parse()?).await?)?;
                }
                "skill-registry-install" if args.len() == 6 => {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)?
                        .as_secs();
                    let directory = PathBuf::from(&args[1]);
                    let directory = if directory.is_absolute() {
                        directory
                    } else {
                        std::env::current_dir()?.join(directory)
                    };
                    output(
                        &registry
                            .install_from_directory(
                                &stores.skills,
                                RegistryInstallRequest {
                                    directory,
                                    metadata_file: args[2].clone(),
                                    archive_file: args[3].clone(),
                                    expected_registry_revision: args[4].parse()?,
                                    expected_catalog_revision: args[5].parse()?,
                                    now_unix: now,
                                },
                            )
                            .await?,
                    )?;
                }
                _ => return Err(HELP.into()),
            }
            Ok::<_, Box<dyn std::error::Error>>(())
        }
        .await;
        #[cfg(not(feature = "skill-registry"))]
        let result: Result<(), Box<dyn std::error::Error>> =
            Err("signed skill registry commands require skill-registry feature".into());
        stores.close().await;
        return result;
    }
    #[cfg(feature = "office")]
    if args[0] == "ingest-office" {
        let result = async {
            if args.len() != 5 {
                return Err(HELP.into());
            }
            let loader: Box<dyn DocumentLoader> = match args[4].as_str() {
                "docx" => Box::new(rag::DocxLoader::default()),
                "xlsx" => Box::new(rag::XlsxLoader::default()),
                "pptx" => Box::new(rag::PptxLoader::default()),
                _ => return Err("Office FORMAT must be docx, xlsx or pptx".into()),
            };
            // Freeze the import's original corpus revision before parsing.
            // Concurrent imports must be inspected/retried explicitly.
            let revision = stores.corpus.snapshot().await?.revision;
            let document = loader
                .load(std::path::Path::new(&args[1]), &args[2], &args[3])
                .await?;
            let snapshot = rag::ingest(
                &stores.corpus,
                document,
                &WindowChunker::default(),
                Some(revision),
            )
            .await?;
            output(&serde_json::json!({"revision":snapshot.revision,"documents":snapshot.documents.len(),"chunks":snapshot.chunks.len(),"format":args[4]}))?;
            Ok::<_, Box<dyn std::error::Error>>(())
        }
        .await;
        stores.close().await;
        return result;
    }
    #[cfg(feature = "database")]
    if matches!(
        args[0].as_str(),
        "queue" | "queue-inspect" | "queue-resume" | "queue-control"
    ) {
        use crate::runtime::database::QueueControl;
        let (db, ns) = stores
            .sql
            .as_ref()
            .ok_or("queue requires explicit SQL storage")?;
        let queue = db.queue(ns.clone());
        let result=async {
            match args[0].as_str() {
                "queue" if args.len()==1=>output(&serde_json::json!({"policy":queue.policy().await?,"jobs":queue.list().await?,"limit":1000}))?,
                "queue-inspect" if args.len()==2=>output(&serde_json::json!({"job":queue.inspect(&args[1]).await?,"runtime_bindings":queue.bindings(&args[1]).await?}))?,
                "queue-resume" if args.len()==5=>{
                    let saved=queue.inspect(&args[1]).await?.ok_or("queue job does not exist")?;
                    output(&queue.resume(&args[1],args[2].parse()?,&saved.host_binding,&args[3],&args[4]).await?)?;
                }
                "queue-control" if args.len()==6=>{
                    if args[3]=="abandon"{output(&queue.abandon(&args[1],args[2].parse()?,&args[4],&args[5]).await?)?;return Ok(());}
                    let control=match args[3].as_str(){"pause"=>QueueControl::Pause{actor:args[4].clone(),note:args[5].clone()},"cancel"=>QueueControl::Cancel{actor:args[4].clone(),note:args[5].clone()},_=>return Err(HELP.into())};
                    output(&queue.control(&args[1],args[2].parse()?,control).await?)?;
                }
                _=>return Err(HELP.into()),
            }
            Ok::<_,Box<dyn std::error::Error>>(())
        }.await;
        stores.close().await;
        return result;
    }
    let runs = stores.runs.clone();
    let corpus = stores.corpus.clone();
    if args[0] == "skills" || args[0].starts_with("skill-") {
        use super::super::skills::*;
        let store = &stores.skills;
        match args[0].as_str() {
            "skills" if args.len() == 1 => output(&store.catalog().await?)?,
            "skill-install" if args.len() == 3 => {
                if config.skill_registry.is_some() {
                    return Err("unsigned installation is disabled by host registry policy; use skill-registry-install".into());
                }
                let path = PathBuf::from(&args[1]);
                let bytes = super::super::store::blocking(move || {
                    use std::io::Read;
                    let mut bytes = Vec::new();
                    std::fs::File::open(path)
                        .map_err(super::super::store::storage)?
                        .take(8 * 1024 * 1024 + 1)
                        .read_to_end(&mut bytes)
                        .map_err(super::super::store::storage)?;
                    if bytes.len() > 8 * 1024 * 1024 {
                        return Err(super::config::config_error("skill archive exceeds 8 MiB"));
                    }
                    Ok(bytes)
                })
                .await?;
                let package = read_skill_archive(&bytes)?;
                let reference = package.reference()?;
                let catalog = store.install(package, args[2].parse()?).await?;
                output(
                    &serde_json::json!({"package":reference,"catalog_revision":catalog.revision,"activated":false}),
                )?;
            }
            "skill-inspect" if args.len() == 2 => {
                let reference: SkillRef = decision_file(&args[1]).await?;
                output(&store.inspect(&reference).await?)?;
            }
            "skill-retire" if args.len() == 3 => {
                let reference: SkillRef = decision_file(&args[1]).await?;
                output(&store.retire(&reference, args[2].parse()?).await?)?;
            }
            _ => return Err(HELP.into()),
        }
        return Ok(());
    }
    if args[0].starts_with("memory") {
        use super::super::memory::*;
        let memory = config
            .memory
            .as_ref()
            .ok_or("long-term memory is not enabled by the host")?;
        let access = memory.access()?;
        let store = stores.memory.clone();
        let manager = MemoryManager::new(&store);
        match args[0].as_str() {
            "memory" if args.len() == 1 => output(&manager.snapshot(&access).await?)?,
            "memory-recall" if args.len() == 2 => {
                output(&manager.recall(&access, &args[1], &memory.recall).await?)?
            }
            "memory-review" if args.len() == 2 => {
                let input: super::MemoryReview = decision_file(&args[1]).await?;
                output(
                    &manager
                        .review(
                            &access,
                            input.expected_revision,
                            &input.id,
                            MemoryReviewDecision {
                                accept: input.accept,
                                replace: input.replace,
                                note: input.note,
                            },
                        )
                        .await?,
                )?;
            }
            "memory-edit" if args.len() == 2 => {
                let input: super::MemoryEdit = decision_file(&args[1]).await?;
                output(
                    &manager
                        .edit(
                            &access,
                            input.expected_revision,
                            &input.id,
                            &input.value,
                            &input.note,
                        )
                        .await?,
                )?;
            }
            "memory-forget" if args.len() == 2 => {
                let input: super::MemoryForget = decision_file(&args[1]).await?;
                output(
                    &manager
                        .forget(&access, input.expected_revision, input.kind, &input.key)
                        .await?,
                )?;
            }
            "memory-extract" if args.len() == 2 => {
                access.require_curator()?;
                let input: super::MemoryExtract = decision_file(&args[1]).await?;
                // Load no MCP/tool credentials for this tool-less operation.
                let sessions = stores.sessions.clone();
                let session = super::super::SessionManager::new(&sessions)
                    .load(&input.session_id)
                    .await?;
                let model = config.model()?;
                let tools = super::super::ToolRegistry::new();
                let agent = super::super::AgentLoop::new(model.as_ref(), &tools, &config.model)
                    .with_label(stores.label(&config)?)
                    .with_limits(config.limits.clone())
                    .with_context(config.context.clone())
                    .with_output_tokens(config.output_tokens);
                let extracted = manager
                    .extract_from_turn(
                        &access,
                        &session,
                        &MemoryExtractionRequest {
                            expected_revision: input.expected_revision,
                            turn_id: input.turn_id,
                            request_id: input.request_id,
                        },
                        &agent,
                        &runs,
                    )
                    .await;
                // This early CLI branch also owns model-attempt SQL leases.
                // Finish their queued release before successful/error exit.
                stores.close().await;
                let extracted = extracted?;
                output(&extracted)?;
                if !extracted.proposals_recorded {
                    return Err(
                        "memory extraction did not complete; inspect the retained run outcome"
                            .into(),
                    );
                }
            }
            _ => return Err(HELP.into()),
        }
        return Ok(());
    }
    match args[0].as_str() {
        "diagnostics" | "trace-export" if args.len() == 3 || args.len() == 5 => {
            let exporting = args[0] == "trace-export";
            if args.len() != if exporting { 5 } else { 3 } {
                return Err(HELP.into());
            }
            let snapshot = super::diagnostic_snapshot(
                &config,
                super::DiagnosticTarget::parse(&args[1])?,
                &args[2],
            )
            .await?;
            if exporting {
                if snapshot.source_revision_key != args[3]
                    || super::diagnostics::export_binding(&config, &snapshot)?.as_deref()
                        != Some(args[4].as_str())
                {
                    return Err("diagnostic revisions changed; inspect again before export".into());
                }
                let cfg = config
                    .observability
                    .as_ref()
                    .and_then(|c| c.otlp.clone())
                    .ok_or("OTLP export is not configured by the host")?;
                let exporter = super::super::observability::OtlpHttpExporter::new(cfg)?;
                let receipt = exporter.export(&snapshot).await;
                exporter.shutdown().await?;
                output(&receipt?)?;
            } else {
                output(
                    &serde_json::json!({"billing_boundaries":snapshot.billing_boundaries(),"export_binding":super::diagnostics::export_binding(&config,&snapshot)?,"export_destination":config.observability.as_ref().and_then(|c|c.otlp.as_ref()).map(|c|&c.endpoint),"snapshot":snapshot,"export_configured":config.observability.as_ref().is_some_and(|c|c.otlp.is_some())}),
                )?;
            }
            return Ok(());
        }
        "list" if args.len() == 1 => {
            output(&runs.list().await?)?;
            return Ok(());
        }
        "report" if args.len() == 2 => {
            use super::super::RunStore;
            let state = runs.inspect(&args[1]).await?.ok_or("run does not exist")?;
            output(&super::verify_report_with_provenance(&state)?)?;
            return Ok(());
        }
        "inspect" | "events" if args.len() == 2 => {
            use super::super::RunStore;
            let state = runs.inspect(&args[1]).await?.ok_or("run does not exist")?;
            if args[0] == "events" {
                output(&state.report.events)?;
            } else {
                output(&state)?;
            }
            return Ok(());
        }
        "knowledge" if args.len() == 1 => {
            output(&corpus.snapshot().await?)?;
            return Ok(());
        }
        "import" if args.len() == 4 => {
            let document = TextLoader
                .load(std::path::Path::new(&args[3]), &args[1], &args[2])
                .await?;
            let snapshot = rag::ingest(&corpus, document, &WindowChunker::default(), None).await?;
            println!(
                "revision {}; {} documents; {} chunks",
                snapshot.revision,
                snapshot.documents.len(),
                snapshot.chunks.len()
            );
            return Ok(());
        }
        "search" if args.len() == 2 => {
            let retriever = super::retrieval::configured(&config).await?;
            output(
                &rag::search(&corpus, retriever.as_ref(), &RetrievalQuery::new(&args[1])).await?,
            )?;
            return Ok(());
        }
        "index-status" if args.len() == 1 => {
            output(&super::retrieval::index_status(&config).await?)?;
            return Ok(());
        }
        "index-build" if args.len() == 3 => {
            output(&super::retrieval::build_index(&config, args[1].parse()?, &args[2]).await?)?;
            return Ok(());
        }
        "index-update" if args.len() == 3 => {
            output(&super::retrieval::update_index(&config, args[1].parse()?, &args[2]).await?)?;
            return Ok(());
        }
        "index-migrate-generation" if args.len() == 3 => {
            output(
                &super::retrieval::migrate_generation(&config, args[1].parse()?, &args[2]).await?,
            )?;
            return Ok(());
        }
        "index-update-abandon" if args.len() == 4 => {
            output(
                &super::retrieval::abandon_update(&config, args[1].parse()?, &args[2], &args[3])
                    .await?,
            )?;
            return Ok(());
        }
        "index-publish-qdrant" if args.len() == 4 => {
            #[cfg(feature = "qdrant")]
            {
                output(
                    &super::retrieval::publish_qdrant_index(
                        &config,
                        args[1].parse()?,
                        &args[2],
                        &args[3],
                    )
                    .await?,
                )?;
                return Ok(());
            }
            #[cfg(not(feature = "qdrant"))]
            return Err("Qdrant publication requires the qdrant feature".into());
        }
        "import-pdf" if args.len() == 4 => {
            let pdf = rag::PdfLoader::new(
                config
                    .research
                    .pdf
                    .clone()
                    .ok_or("PDF ingestion is not configured")?,
            )?;
            let document = pdf
                .load(std::path::Path::new(&args[3]), &args[1], &args[2])
                .await?;
            let snapshot = rag::ingest(&corpus, document, &WindowChunker::default(), None).await?;
            output(
                &serde_json::json!({"revision":snapshot.revision,"documents":snapshot.documents.len(),"chunks":snapshot.chunks.len()}),
            )?;
            return Ok(());
        }
        "import-web" if args.len() == 4 => {
            let web = rag::WebClient::new(
                config
                    .research
                    .web
                    .clone()
                    .ok_or("web ingestion is not configured")?,
            )?;
            let document = web.fetch(&args[3], &args[1], &args[2]).await?;
            let snapshot = rag::ingest(&corpus, document, &WindowChunker::default(), None).await?;
            output(
                &serde_json::json!({"revision":snapshot.revision,"documents":snapshot.documents.len(),"chunks":snapshot.chunks.len()}),
            )?;
            return Ok(());
        }
        "web-search" if args.len() == 2 => {
            let search = config
                .research
                .search
                .clone()
                .ok_or("web search is not configured")?;
            let key = super::config::secret(&search.key_env)?;
            output(
                &rag::WebSearch::new(search, &key)?
                    .search(&args[1], 5)
                    .await?,
            )?;
            return Ok(());
        }
        _ => {}
    }
    let app = Box::pin(Application::open(config)).await?;
    let outcome:Result<(),Box<dyn std::error::Error>>=async {match args[0].as_str() {
        "serve" if args.len() <= 2 => {
            let address = args
                .get(1)
                .map_or("127.0.0.1:8080", String::as_str)
                .parse::<std::net::SocketAddr>()?;
            if !address.ip().is_loopback() {
                return Err("CLI serve binds loopback only; use the library behind your authenticated TLS deployment for remote access".into());
            }
            let token = super::config::secret("TASKLOOM_API_TOKEN")?;
            let listener = tokio::net::TcpListener::bind(address).await?;
            println!(
                "taskloom UI/API: http://{} (bearer token from TASKLOOM_API_TOKEN)",
                listener.local_addr()?
            );
            let router = super::router(Arc::clone(&app), token)?;
            // Ctrl+C first stops the listener (axum stops accepting as soon as
            // the graceful-shutdown future completes and closes keep-alive
            // connections after their current request); only then are workers
            // signalled, so no new job can start during the shutdown grace.
            let (stopped, accepting_stopped) = tokio::sync::oneshot::channel::<()>();
            let server = axum::serve(listener, router).with_graceful_shutdown(async move {
                shutdown_signal().await;
                let _ = stopped.send(());
            });
            let workers = async {
                if accepting_stopped.await.is_ok() {
                    app.shutdown(Duration::from_secs(5)).await
                }else{Ok(())}
            };
            let server = std::future::IntoFuture::into_future(server);
            let (served, stopped) = tokio::join!(server, workers);
            served?;
            stopped?;
        }
        #[cfg(feature="database")]
        "queue-configure" if args.len()==5=>{
            let limits:Option<crate::runtime::database::QueueLimits>=decision_file(&args[1]).await?;
            output(&app.configure_queue(limits,args[2].parse()?,&args[3],&args[4]).await?)?;
        }
        #[cfg(feature="database")]
        "queue-submit" if args.len()==3=>{
            let task:super::queue::QueuedTask=decision_file(&args[1]).await?;
            output(&app.enqueue_task(task,&args[2]).await?)?;
        }
        #[cfg(feature="database")]
        "worker-once"|"worker" if args.len()==2=>{
            let stop=crate::CancelToken::new();let signal=stop.clone();
            let handler=tokio::spawn(async move{shutdown_signal().await;signal.cancel();});
            let result=async {
                loop {
                    let job=app.work_queue_once(&args[1],&stop).await?;
                    if job.is_some()||args[0]=="worker-once"{output(&job).map_err(super::super::store::storage)?;}
                    if args[0]=="worker-once"||stop.is_cancelled(){break;}
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                Ok::<_,RuntimeError>(())
            }.await;
            handler.abort();result?;
        }
        "run" if args.len() == 3 => {
            app.start(&args[1], &args[2]).await?;
            wait(&app, &args[1]).await?;
        }
        "resume" if args.len() == 2 => {
            app.resume(&args[1]).await?;
            wait(&app, &args[1]).await?;
        }
        "approve" | "reject" if args.len() == 5 => output(
            &app.decide(
                &args[1],
                &args[2],
                ApprovalDecision {
                    approved: args[0] == "approve",
                    actor: args[3].clone(),
                    note: args[4].clone(),
                },
            )
            .await?,
        )?,
        "cancel" if args.len() == 4 => {
            app.cancel(&args[1], &args[2], &args[3]).await?;
            output(&app.inspect(&args[1]).await?)?;
        }
        "reconcile" if args.len() == 4 => {
            let bytes = tokio::fs::read(&args[3]).await?;
            if bytes.len() > 1024 * 1024 {
                return Err("decision exceeds 1 MiB".into());
            }
            let decision: RecoveryDecision = serde_json::from_slice(&bytes)?;
            output(&app.reconcile(&args[1], &args[2], decision).await?)?;
        }
        _ => return Err(HELP.into()),
    }
    Ok(())}.await;
    if args[0] != "serve" {
        let shutdown = app.shutdown(Duration::from_secs(5)).await;
        stores.close().await;
        outcome?;
        shutdown?;
    } else {
        outcome?;
    }
    Ok(())
}
fn output(value: &impl Serialize) -> Result<(), serde_json::Error> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}
async fn decision_file<T: serde::de::DeserializeOwned>(
    path: &str,
) -> Result<T, Box<dyn std::error::Error>> {
    // Bound file I/O itself rather than allocating an arbitrary local file.
    let path = PathBuf::from(path);
    let bytes = super::super::store::blocking(move || {
        use std::io::Read;
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .map_err(super::super::store::storage)?
            .take(1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(super::super::store::storage)?;
        if bytes.len() > 1024 * 1024 {
            return Err(super::config::config_error(
                "memory request file exceeds 1 MiB",
            ));
        }
        Ok(bytes)
    })
    .await?;
    Ok(serde_json::from_slice(&bytes)?)
}
async fn wait(app: &Application, id: &str) -> Result<(), Box<dyn std::error::Error>> {
    loop {
        let job = app.job(id)?;
        if !job.active {
            if let Some(error) = job.error {
                return Err(error.into());
            }
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let state = app.inspect(id).await?;
    output(&state)?;
    if state.status == RunStatus::Finished
        && state.report.stop_reason != super::super::StopReason::Completed
    {
        return Err(
            RuntimeError::Conflict(format!("run stopped: {:?}", state.report.stop_reason)).into(),
        );
    }
    Ok(())
}

/// Containers send SIGTERM; interactive users normally send Ctrl+C. Both use
/// the same durable cancellation/drain path rather than an abrupt exit.
pub(super) async fn shutdown_signal() {
    #[cfg(unix)]
    {
        if let Ok(mut terminate) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = terminate.recv() => {} }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
