//! Explicit local source grants and recoverable, CAS-fenced corpus mutations.
//! The CLI reads one immutable manifest. No model or HTTP caller selects paths.
use super::*;
use rag::{Chunk, Chunker, Document};
use sha2::Digest;
use std::collections::{BTreeMap, BTreeSet};

mod authorization;
pub use authorization::{
    migrate_source_authorization, source_sync_status, SourceAuthorizationPlan,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalSourceGrant {
    pub id: String,
    pub title: String,
    /// Exact absolute regular UTF-8 file; no recursive scans or URL resolution.
    pub path: PathBuf,
    /// Missing files are errors unless deletion of this owned ID is authorized.
    pub delete_when_missing: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceSyncManifest {
    pub version: u32,
    pub sources: Vec<LocalSourceGrant>,
    /// Explicitly spend from the existing durable embedding cap after sync.
    pub update_index: bool,
}
impl SourceSyncManifest {
    pub fn validate(&self) -> Result<(), RuntimeError> {
        if self.version != 1 || self.sources.len() > 64 {
            return Err(config_error(
                "source sync requires version1 and0..64 exact local grants",
            ));
        }
        let mut ids = BTreeSet::new();
        let mut paths = BTreeSet::new();
        for source in &self.sources {
            if source.id.trim().is_empty()
                || source.id.len() > 512
                || source.title.trim().is_empty()
                || source.title.len() > 4096
                || !source.path.is_absolute()
                || source.path.components().any(|c| {
                    matches!(
                        c,
                        std::path::Component::ParentDir | std::path::Component::CurDir
                    )
                })
                || !ids.insert(&source.id)
                || !paths.insert(&source.path)
            {
                return Err(config_error("invalid, relative or duplicate source grant"));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SyncOperation {
    id: String,
    before: String,
    after: String,
    revision: u64,
    document: Option<Document>,
    chunks: Vec<Chunk>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SyncJournal {
    version: u32,
    binding: String,
    owned: BTreeMap<String, String>,
    target_owned: BTreeMap<String, String>,
    operations: Vec<SyncOperation>,
    cursor: usize,
    complete: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    authorization_history: Vec<authorization::Change>,
}
enum SyncGuard {
    File {
        _lock: Lock,
        path: PathBuf,
    },
    #[cfg(feature = "database")]
    Sql(crate::runtime::database::SqlObjectLease),
}
impl SyncGuard {
    async fn save(&self, journal: &SyncJournal) -> Result<(), RuntimeError> {
        match self {
            Self::File { path, .. } => {
                let path = path.clone();
                let journal = journal.clone();
                blocking(move || atomic_write(&path, &journal, INDEX_LIMIT)).await
            }
            #[cfg(feature = "database")]
            Self::Sql(lease) => lease.save(journal).await,
        }
    }
    async fn check(&self) -> Result<(), RuntimeError> {
        match self {
            Self::File { .. } => Ok(()),
            #[cfg(feature = "database")]
            Self::Sql(lease) => lease.verify_ownership().await,
        }
    }
}
async fn journal(
    config: &AppConfig,
    stores: &AppStores,
) -> Result<(SyncGuard, Option<SyncJournal>), RuntimeError> {
    #[cfg(feature = "database")]
    if let Some((db, ns)) = &stores.sql {
        let objects = db.objects(ns.clone());
        let guard = objects.acquire("local-source-sync").await?;
        let value = objects.load("local-source-sync").await?;
        return Ok((SyncGuard::Sql(guard), value));
    }
    let _ = stores;
    let root = root(config)?;
    blocking(move || {
        let lock = lock(&root, "sources.lock")?;
        let path = root.join("sources.json");
        let value = read_json(&path, INDEX_LIMIT)?;
        Ok((SyncGuard::File { _lock: lock, path }, value))
    })
    .await
}

async fn load(source: &LocalSourceGrant) -> Result<Option<Document>, RuntimeError> {
    let grant = source.clone();
    blocking(move || match std::fs::symlink_metadata(&grant.path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && grant.delete_when_missing => {
            Ok(None)
        }
        Err(_) => Err(config_error(
            "granted local source unavailable; deletion not inferred",
        )),
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(config_error(
                    "source grant must name a regular file, not a link",
                ));
            }
            let file = std::fs::File::open(&grant.path).map_err(storage)?;
            read_granted_file(file, &grant).map(Some)
        }
    })
    .await
}
#[cfg(target_os = "linux")]
fn opened_path(file: &std::fs::File) -> Result<PathBuf, RuntimeError> {
    use std::os::fd::AsRawFd;
    std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).map_err(|_| {
        config_error("cannot verify exact opened source handle; readable procfs required")
    })
}
#[cfg(windows)]
fn opened_path(file: &std::fs::File) -> Result<PathBuf, RuntimeError> {
    use std::os::windows::{ffi::OsStringExt, io::AsRawHandle};
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFinalPathNameByHandleW(
            handle: *mut std::ffi::c_void,
            path: *mut u16,
            size: u32,
            flags: u32,
        ) -> u32;
    }
    let mut buffer = vec![0u16; 32768];
    // SAFETY: file owns a live handle, buffer is writable for its supplied
    // length; flags0 requests the normalized final DOS path, not source bytes.
    let length = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            0,
        )
    } as usize;
    if length == 0 || length >= buffer.len() {
        return Err(config_error("cannot verify exact opened source handle"));
    }
    Ok(std::ffi::OsString::from_wide(&buffer[..length]).into())
}
#[cfg(not(any(windows, target_os = "linux")))]
fn opened_path(_: &std::fs::File) -> Result<PathBuf, RuntimeError> {
    Err(config_error(
        "exact local source handle grants currently support Windows and Linux only",
    ))
}
fn same_granted_path(actual: &Path, expected: &Path) -> bool {
    #[cfg(windows)]
    {
        let normalize = |path: &Path| {
            let value = path.to_string_lossy().replace('/', "\\");
            if let Some(unc) = value.strip_prefix(r"\\?\UNC\") {
                format!(r"\\{unc}")
            } else {
                value.strip_prefix(r"\\?\").unwrap_or(&value).to_owned()
            }
        };
        // Windows directories may explicitly enable case sensitivity. Exact
        // case avoids aliasing two distinct files even on that configuration.
        normalize(actual) == normalize(expected)
    }
    #[cfg(not(windows))]
    {
        actual == expected
    }
}
fn read_granted_file(
    mut file: std::fs::File,
    grant: &LocalSourceGrant,
) -> Result<Document, RuntimeError> {
    use std::io::Read;
    let before = file.metadata().map_err(storage)?;
    if !before.is_file() {
        return Err(config_error("opened source handle is not a regular file"));
    }
    let actual = opened_path(&file)?;
    if !same_granted_path(&actual, &grant.path) {
        return Err(config_error(
            "opened source handle resolves outside its exact grant",
        ));
    }
    // No path is reopened after handle validation. A later rename/reparse
    // cannot redirect this read to a different file.
    let mut bytes = Vec::new();
    (&mut file)
        .take((rag::MAX_DOCUMENT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(storage)?;
    if bytes.len() > rag::MAX_DOCUMENT_BYTES {
        return Err(config_error("source exceeds byte limit"));
    }
    let after = file.metadata().map_err(storage)?;
    if before.len() != after.len()
        || before.modified().map_err(storage)? != after.modified().map_err(storage)?
    {
        return Err(RuntimeError::Conflict(
            "source changed while reading opened handle".into(),
        ));
    }
    let text = String::from_utf8(bytes).map_err(|_| config_error("source must be UTF-8"))?;
    let mut document = Document {
        id: grant.id.clone(),
        title: grant.title.clone(),
        source: grant.path.to_string_lossy().into_owned(),
        text,
        metadata: Default::default(),
    };
    document
        .metadata
        .insert("source_sync".into(), "local-fixed-v1".into());
    document.metadata.insert(
        "source_sha256".into(),
        hex::encode(sha2::Sha256::digest(document.text.as_bytes())),
    );
    document.validate()?;
    Ok(document)
}

/// Apply or resume one immutable source plan. It owns only IDs it created, and
/// refuses manual edits rather than overwriting them. An interrupted mutation
/// is reconciled against exact whole-corpus before/after hashes, never guessed.
pub async fn sync_sources(
    config: &AppConfig,
    manifest: &SourceSyncManifest,
) -> Result<Value, RuntimeError> {
    config.validate()?;
    manifest.validate()?;
    if manifest.update_index && !config.retrieval.incremental_index {
        return Err(config_error(
            "automatic paid source updates require explicit incremental_index",
        ));
    }
    let stores = AppStores::open(config).await?;
    let result = sync_with_stores(config, &stores, manifest).await;
    stores.close().await;
    result
}
async fn sync_with_stores(
    config: &AppConfig,
    stores: &AppStores,
    manifest: &SourceSyncManifest,
) -> Result<Value, RuntimeError> {
    let binding = fingerprint(&(manifest, stores.identity()))?;
    let (guard, previous) = journal(config, stores).await?;
    let mut state = if let Some(previous) = previous {
        if !matches!(previous.version, 1 | 2)
            || previous.binding != binding
            || previous.cursor > previous.operations.len()
            || previous.operations.len() > 64
        {
            return Err(config_error(
                "source journal version/grants/dataset changed; explicit migration required",
            ));
        }
        authorization::validate_history(&previous)?;
        previous
    } else {
        SyncJournal {
            version: 1,
            binding,
            owned: BTreeMap::new(),
            target_owned: BTreeMap::new(),
            operations: Vec::new(),
            cursor: 0,
            complete: true,
            authorization_history: Vec::new(),
        }
    };
    let resumed = !state.complete;
    if state.complete {
        let mut snapshot = stores.corpus.snapshot().await?;
        state.operations.clear();
        state.cursor = 0;
        state.target_owned = state.owned.clone();
        // Read and validate all sources before committing the first mutation.
        for source in &manifest.sources {
            let current = snapshot.documents.get(&source.id);
            let current_binding = current.map(fingerprint).transpose()?;
            if current_binding.as_ref() != state.owned.get(&source.id) {
                return Err(RuntimeError::Conflict(
                    "source ID is unowned or manually modified; no overwrite/delete".into(),
                ));
            }
            let desired = load(source).await?;
            let desired_binding = desired.as_ref().map(fingerprint).transpose()?;
            if current_binding == desired_binding {
                continue;
            }
            let before = fingerprint(&snapshot)?;
            let revision = snapshot.revision;
            let chunks = desired
                .as_ref()
                .map(|d| rag::WindowChunker::default().split(d))
                .transpose()?
                .unwrap_or_default();
            snapshot.chunks.retain(|c| c.document_id != source.id);
            snapshot.chunks.extend(chunks.clone());
            if let Some(document) = &desired {
                snapshot
                    .documents
                    .insert(source.id.clone(), document.clone());
                state.target_owned.insert(
                    source.id.clone(),
                    desired_binding.expect("present document"),
                );
            } else {
                snapshot.documents.remove(&source.id);
                state.target_owned.remove(&source.id);
            }
            snapshot.revision = revision
                .checked_add(1)
                .ok_or_else(|| config_error("source revision overflow"))?;
            snapshot.validate()?;
            state.operations.push(SyncOperation {
                id: source.id.clone(),
                before,
                after: fingerprint(&snapshot)?,
                revision,
                document: desired,
                chunks,
            });
        }
        state.complete = false;
        guard.save(&state).await?; // Intent persisted before any corpus mutation.
    }
    while state.cursor < state.operations.len() {
        let op = &state.operations[state.cursor];
        let current = stores.corpus.snapshot().await?;
        let actual = fingerprint(&current)?;
        if actual == op.before {
            guard.check().await?;
            let applied = if let Some(document) = &op.document {
                stores
                    .corpus
                    .replace(document.clone(), op.chunks.clone(), Some(op.revision))
                    .await?
            } else {
                stores.corpus.remove(&op.id, Some(op.revision)).await?
            };
            if fingerprint(&applied)? != op.after {
                return Err(config_error(
                    "source mutation result differs from durable intent",
                ));
            }
        } else if actual != op.after {
            return Err(RuntimeError::Conflict(
                "corpus changed during source sync; no automatic overwrite or rebase".into(),
            ));
        }
        state.cursor += 1;
        guard.save(&state).await?;
    }
    state.owned = state.target_owned.clone();
    state.complete = true;
    guard.save(&state).await?;
    let snapshot = stores.corpus.snapshot().await?;
    // Release the source guard only after the plan is committed. Index builds
    // have their own journal/lease and reject unknown prior paid attempts.
    let index = if manifest.update_index {
        Some(
            generation::update_with_stores(
                config,
                stores,
                snapshot.revision,
                &fingerprint(&config.retrieval)?,
            )
            .await?,
        )
    } else {
        None
    };
    Ok(
        json!({"source_manifest_binding":state.binding,"resumed_frozen_plan":resumed,"operations":state.operations.len(),
        "corpus_revision":snapshot.revision,"owned_sources":state.owned.len(),"index_update":index,
        "corpus_index_transaction":false,"restart_required": !config.retrieval.live_index}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn opened_outside_handle_is_refused_before_reading_even_after_regular_grant_validation() {
        use std::io::Seek;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("granted.md");
        let outside = dir.path().join("outside.md");
        std::fs::write(&path, "The explicitly granted file.").unwrap();
        std::fs::write(&outside, "Outside private sentinel must not be read.").unwrap();
        let grant = LocalSourceGrant {
            id: "exact".into(),
            title: "Exact".into(),
            path: path.clone(),
            delete_when_missing: false,
        };
        assert!(std::fs::symlink_metadata(&path).unwrap().is_file());
        // Deterministically inject the actual open result after the old
        // precheck stage. A changed path must not authorize this handle.
        let mut original = std::fs::File::open(&outside).unwrap();
        let result = read_granted_file(original.try_clone().unwrap(), &grant);
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("outside its exact grant"));
        assert_eq!(
            original.stream_position().unwrap(),
            0,
            "reject before consuming any outside source bytes"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn controlled_symlink_switch_between_precheck_and_open_is_refused_by_final_handle() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("granted.md");
        let outside = dir.path().join("outside.md");
        std::fs::write(&path, "Original authorized contents.").unwrap();
        std::fs::write(&outside, "Unapproved contents.").unwrap();
        let grant = LocalSourceGrant {
            id: "exact".into(),
            title: "Exact".into(),
            path: path.clone(),
            delete_when_missing: false,
        };
        assert!(std::fs::symlink_metadata(&path).unwrap().is_file());
        assert_eq!(std::fs::canonicalize(&path).unwrap(), path);
        std::fs::remove_file(&path).unwrap();
        symlink(&outside, &path).unwrap();
        let followed = std::fs::File::open(&path).unwrap();
        assert!(read_granted_file(followed, &grant)
            .unwrap_err()
            .to_string()
            .contains("outside its exact grant"));
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn regular_granted_handle_reads_the_exact_file_without_path_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("granted.md");
        std::fs::write(&path, "Authorized source bytes only.").unwrap();
        let grant = LocalSourceGrant {
            id: "exact".into(),
            title: "Exact".into(),
            path: path.clone(),
            delete_when_missing: false,
        };
        let result = read_granted_file(std::fs::File::open(&path).unwrap(), &grant).unwrap();
        assert_eq!(result.text, "Authorized source bytes only.");
        assert_eq!(result.source, path.to_string_lossy());
        assert_eq!(result.metadata["source_sync"], "local-fixed-v1");
    }
    #[tokio::test]
    async fn committed_mutation_with_unacknowledged_cursor_resumes_exact_plan_once() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = AppConfig {
            state_dir: dir.path().join("state"),
            ..Default::default()
        };
        let source = dir.path().join("owned.md");
        std::fs::write(&source, "First frozen source contents.").unwrap();
        let manifest = SourceSyncManifest {
            version: 1,
            update_index: false,
            sources: vec![LocalSourceGrant {
                id: "owned".into(),
                title: "Owned".into(),
                path: source.clone(),
                delete_when_missing: true,
            }],
        };
        sync_sources(&cfg, &manifest).await.unwrap();
        let path = cfg.state_dir.join("retrieval/sources.json");
        let mut intent: SyncJournal = read_json(&path, INDEX_LIMIT).unwrap().unwrap();
        // Preserve the exact durable prefix preceding the already committed
        // corpus mutation, as a lost cursor-save acknowledgment control.
        intent.complete = false;
        intent.cursor = 0;
        intent.owned.clear();
        atomic_write(&path, &intent, INDEX_LIMIT).unwrap();
        std::fs::write(&source, "Changed after the original plan was authorized.").unwrap();
        let resumed = sync_sources(&cfg, &manifest).await.unwrap();
        assert_eq!(resumed["resumed_frozen_plan"], true);
        assert_eq!(resumed["corpus_revision"], 1);
        let store = rag::FileCorpusStore::new(cfg.state_dir.join("knowledge"));
        assert_eq!(
            store.snapshot().await.unwrap().documents["owned"].text,
            "First frozen source contents."
        );
        let next = sync_sources(&cfg, &manifest).await.unwrap();
        assert_eq!(next["resumed_frozen_plan"], false);
        assert_eq!(next["corpus_revision"], 2);
    }
    #[tokio::test]
    async fn interrupted_source_plan_refuses_unrelated_concurrent_corpus_changes() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = AppConfig {
            state_dir: dir.path().join("state"),
            ..Default::default()
        };
        let source = dir.path().join("owned.md");
        std::fs::write(&source, "Frozen source.").unwrap();
        let manifest = SourceSyncManifest {
            version: 1,
            update_index: false,
            sources: vec![LocalSourceGrant {
                id: "owned".into(),
                title: "Owned".into(),
                path: source,
                delete_when_missing: false,
            }],
        };
        sync_sources(&cfg, &manifest).await.unwrap();
        let path = cfg.state_dir.join("retrieval/sources.json");
        let mut intent: SyncJournal = read_json(&path, INDEX_LIMIT).unwrap().unwrap();
        intent.complete = false;
        intent.cursor = 0;
        intent.owned.clear();
        atomic_write(&path, &intent, INDEX_LIMIT).unwrap();
        let store = rag::FileCorpusStore::new(cfg.state_dir.join("knowledge"));
        rag::ingest(
            &store,
            Document {
                id: "foreign".into(),
                title: "Foreign".into(),
                source: "fixture:foreign".into(),
                text: "Concurrent authorized import".into(),
                metadata: Default::default(),
            },
            &rag::WindowChunker::default(),
            Some(1),
        )
        .await
        .unwrap();
        assert!(sync_sources(&cfg, &manifest)
            .await
            .unwrap_err()
            .to_string()
            .contains("corpus changed"));
        assert_eq!(store.snapshot().await.unwrap().revision, 2);
        let retained: SyncJournal = read_json(&path, INDEX_LIMIT).unwrap().unwrap();
        assert!(!retained.complete);
        assert_eq!(retained.cursor, 0);
    }
}
