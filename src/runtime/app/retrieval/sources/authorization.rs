//! Explicit authorization replacement, without reading a new path or deleting
//! any corpus data. Revoked source documents become manual, unowned documents.
use super::*;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceAuthorizationPlan {
    pub version: u32,
    pub expected_journal_binding: String,
    pub expected_corpus_revision: u64,
    pub previous_manifest: SourceSyncManifest,
    pub new_manifest: SourceSyncManifest,
    /// Required acknowledgement: revocation never implies corpus deletion.
    pub retain_revoked_documents: bool,
    pub note: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Change {
    from_binding: String,
    to_binding: String,
    journal_before: String,
    corpus_snapshot: String,
    plan_binding: String,
    note_sha256: String,
    revoked_source_id_hashes: Vec<String>,
}

fn is_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub(super) fn validate_history(state: &SyncJournal) -> Result<(), RuntimeError> {
    if state.authorization_history.len() > 64
        || state.version == 1 && !state.authorization_history.is_empty()
        || state.version == 2 && state.authorization_history.is_empty()
    {
        return Err(config_error("invalid source authorization audit/version"));
    }
    let mut previous = None;
    for entry in &state.authorization_history {
        if [
            &entry.from_binding,
            &entry.to_binding,
            &entry.journal_before,
            &entry.corpus_snapshot,
            &entry.plan_binding,
            &entry.note_sha256,
        ]
        .iter()
        .any(|v| !is_hash(v))
            || entry.revoked_source_id_hashes.len() > 64
            || entry.revoked_source_id_hashes.iter().any(|v| !is_hash(v))
            || previous.is_some_and(|v| v != entry.from_binding)
        {
            return Err(config_error("invalid source authorization audit chain"));
        }
        previous = Some(entry.to_binding.as_str());
    }
    if previous.is_some_and(|v| v != state.binding) {
        return Err(config_error("source authorization audit binding differs"));
    }
    Ok(())
}

async fn read_journal(
    config: &AppConfig,
    stores: &AppStores,
) -> Result<Option<SyncJournal>, RuntimeError> {
    #[cfg(feature = "database")]
    if let Some((db, ns)) = &stores.sql {
        return db.objects(ns.clone()).load("local-source-sync").await;
    }
    let _ = stores;
    let path = root(config)?.join("sources.json");
    blocking(move || read_json(&path, INDEX_LIMIT)).await
}

/// A cold storage read. No lease is acquired, no source is read, and no model,
/// connector or telemetry client is constructed. SQL still needs its identity.
pub async fn source_sync_status(config: &AppConfig) -> Result<Value, RuntimeError> {
    let stores = AppStores::open(config).await?;
    let result = async {
        let state = read_journal(config, &stores).await?;
        let snapshot = stores.corpus.snapshot().await?;
        if let Some(state) = state {
            if !matches!(state.version, 1 | 2) || state.cursor > state.operations.len() || state.operations.len() > 64 {
                return Err(config_error("invalid source journal"));
            }
            validate_history(&state)?;
            Ok(json!({"present":true,"version":state.version,"journal_binding":fingerprint(&state)?,
                "source_manifest_binding":state.binding,"complete":state.complete,
                "pending_operations":state.operations.len()-state.cursor,"owned_sources":state.owned.len(),
                "authorization_changes":state.authorization_history.len(),"corpus_revision":snapshot.revision,
                "corpus_binding":fingerprint(&snapshot)?,"source_reads":0,"model_calls":0}))
        } else {
            Ok(json!({"present":false,"corpus_revision":snapshot.revision,"source_reads":0,"model_calls":0}))
        }
    }.await;
    stores.close().await;
    result
}

/// Adopt exactly the reviewed manifest in the same dataset. This is a host-only
/// action. It never replays an interrupted mutation, adopts an unowned ID,
/// reads a newly granted path, clears spending, or rebuilds an index.
pub async fn migrate_source_authorization(
    config: &AppConfig,
    plan: &SourceAuthorizationPlan,
) -> Result<Value, RuntimeError> {
    config.validate()?;
    plan.previous_manifest.validate()?;
    plan.new_manifest.validate()?;
    if plan.version != 1
        || !is_hash(&plan.expected_journal_binding)
        || !plan.retain_revoked_documents
        || plan.note.trim().is_empty()
        || plan.note.len() > 4096
    {
        return Err(config_error("source authorization requires exact journal, retained documents acknowledgement and bounded review note"));
    }
    if plan.new_manifest.update_index && !config.retrieval.incremental_index {
        return Err(config_error(
            "new manifest paid updates require explicit incremental_index",
        ));
    }
    let stores = AppStores::open(config).await?;
    let result = async {
        let (guard, previous) = journal(config, &stores).await?;
        let mut state = previous.ok_or_else(|| config_error("source authorization migration requires an existing journal"))?;
        if !matches!(state.version, 1 | 2) || !state.complete || state.cursor != state.operations.len()
            || state.operations.len() > 64 {
            return Err(config_error("unfinished source mutation must be reconciled with its original manifest, not migrated"));
        }
        validate_history(&state)?;
        if state.authorization_history.len() >= 64 {
            return Err(config_error("source authorization audit full; explicitly archive and migrate, never truncate"));
        }
        let before = fingerprint(&state)?;
        if before != plan.expected_journal_binding
            || state.binding != fingerprint(&(&plan.previous_manifest, stores.identity()))? {
            return Err(RuntimeError::Conflict("source authorization journal/previous grants/dataset changed".into()));
        }
        let new_binding = fingerprint(&(&plan.new_manifest, stores.identity()))?;
        if new_binding == state.binding {
            return Err(config_error("source authorization plan must change the reviewed grants"));
        }
        // Match the source-sync lock order. Keeping the index guard until the
        // journal commit prevents checking a pending state concurrently with a
        // new paid update. No provider credentials or HTTP client is loaded.
        let resources = Resources::new(config, &stores)?;
        let index_guard = resources.acquire().await?;
        if let Some(StoredIndex::Generation(generation)) = resources.stored_index().await? {
            generation.validate()?;
            if generation.pending.is_some() {
                return Err(config_error("unknown incremental result must be resolved explicitly before changing source grants"));
            }
        }
        let snapshot = stores.corpus.snapshot().await?;
        if snapshot.revision != plan.expected_corpus_revision {
            return Err(RuntimeError::Conflict("corpus changed before source authorization migration".into()));
        }
        let retained: BTreeSet<_> = plan.new_manifest.sources.iter().map(|s| s.id.clone()).collect();
        for id in &retained {
            let current = snapshot.documents.get(id).map(fingerprint).transpose()?;
            if current.as_ref() != state.owned.get(id) {
                return Err(RuntimeError::Conflict("new source ID is unowned or manually modified; migration cannot adopt or overwrite it".into()));
            }
        }
        let revoked = state.owned.keys().filter(|id| !retained.contains(*id)).map(fingerprint).collect::<Result<Vec<_>,_>>()?;
        state.authorization_history.push(Change {
            from_binding: state.binding.clone(), to_binding: new_binding.clone(), journal_before: before,
            corpus_snapshot: fingerprint(&snapshot)?, plan_binding: fingerprint(plan)?,
            note_sha256: hex::encode(sha2::Sha256::digest(plan.note.as_bytes())),
            revoked_source_id_hashes: revoked.clone(),
        });
        state.version = 2;
        state.binding = new_binding;
        state.owned.retain(|id, _| retained.contains(id));
        state.target_owned = state.owned.clone();
        state.operations.clear();
        state.cursor = 0;
        validate_history(&state)?;
        guard.check().await?;
        // Corpus/index/ledgers are untouched. An acknowledgement lost here
        // requires status inspection; an old plan cannot be automatically used.
        match (&guard, &index_guard) {
            (SyncGuard::File { .. }, BuildGuard::File { .. }) => guard.save(&state).await?,
            #[cfg(feature = "database")]
            (SyncGuard::Sql(source), BuildGuard::Sql(index)) => source.save_with_peer(&state, index).await?,
            #[cfg(feature = "database")]
            _ => return Err(config_error("source and index guards use different backends")),
        }
        Ok(json!({"migrated":true,"journal_binding":fingerprint(&state)?,
            "source_manifest_binding":state.binding,"authorization_changes":state.authorization_history.len(),
            "revoked_sources":revoked.len(),"revoked_documents_retained":true,
            "corpus_revision":snapshot.revision,"model_calls":0,"source_reads":0,"index_changed":false}))
    }.await;
    stores.close().await;
    result
}
