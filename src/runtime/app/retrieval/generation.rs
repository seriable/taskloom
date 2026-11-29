//! One atomic index with its captured corpus snapshot. The corpus itself is a
//! separate object: readers reject stale generations instead of claiming a
//! cross-object transaction. A deletion tombstone never falls back to
//! a legacy index, and a missing old snapshot never authorizes guessed reuse.
use super::*;
use rag::{CorpusSnapshot, EmbeddingIndexUpdateReceipt};

struct LiveRetriever {
    config: AppConfig,
    resources: Resources,
    model: Arc<dyn EmbeddingModel>,
    identity: String,
}
pub(super) fn live_retriever(
    config: &AppConfig,
    resources: Resources,
    dataset_identity: &str,
) -> Result<Arc<dyn Retriever>, RuntimeError> {
    let cfg = config
        .retrieval
        .embedding
        .clone()
        .ok_or_else(|| config_error("live index requires embedding configuration"))?;
    let identity = format!(
        "app-live-generation-v1:{}",
        fingerprint(&(
            &config.retrieval,
            dataset_identity,
            resources.model_identity(&cfg)?
        ))?
    );
    let model = Arc::new(MeteredEmbedding::new(cfg, resources.clone(), None)?);
    Ok(Arc::new(LiveRetriever {
        config: config.clone(),
        resources,
        model,
        identity,
    }))
}
impl Retriever for LiveRetriever {
    fn identity(&self) -> Option<String> {
        Some(self.identity.clone())
    }
    fn retrieve<'a>(
        &'a self,
        snapshot: &'a CorpusSnapshot,
        query: &'a rag::RetrievalQuery,
    ) -> BoxFuture<'a, Result<Vec<rag::ScoredChunk>, RuntimeError>> {
        Box::pin(async move {
            query.validate()?;
            snapshot.validate()?;
            let generation =
                match self.resources.stored_index().await? {
                    Some(StoredIndex::Generation(g)) => g,
                    _ => return Err(config_error(
                        "live query requires an explicitly built generation; no query-time rebuild",
                    )),
                };
            generation.validate()?;
            if fingerprint(snapshot)? != fingerprint(&generation.snapshot)? {
                return Err(RuntimeError::Conflict("corpus and published generation differ; synchronize and update explicitly before querying".into()));
            }
            // A pending outcome is never a signal to repeat a paid update.
            if generation.pending.is_some() {
                return Err(config_error(
                    "incremental outcome pending/unknown; live query refused",
                ));
            }
            let Some(index) = generation.index else {
                return Ok(Vec::new());
            };
            if index.document_context != self.config.retrieval.embedding_document_context {
                return Err(config_error("live generation document context differs"));
            }
            // All stale/scope/model checks precede the paid query embedding.
            validate_index_policy(&index, &self.config.retrieval)?;
            index.validate(snapshot, &self.model.identity())?;
            let vector = local_vector(&self.config, index, self.model.clone(), snapshot)?;
            let lexical = Arc::new(ConfiguredLexicalRetriever::new(
                self.config.retrieval.lexical.clone(),
            )?);
            let inner = HybridRetriever::new(lexical, vector)
                .with_fusion(
                    self.config.retrieval.lexical_weight,
                    self.config.retrieval.semantic_weight,
                    self.config.retrieval.rank_constant,
                    self.config.retrieval.candidate_k,
                )?
                .with_semantic_gate(self.config.retrieval.require_semantic_match)?;
            constrain_identifiers(&self.config, Arc::new(inner))?
                .retrieve(snapshot, query)
                .await
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexGeneration {
    pub version: u32,
    pub snapshot: CorpusSnapshot,
    pub index: Option<EmbeddingIndex>,
    pub update: Option<EmbeddingIndexUpdateReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<IndexUpdateIntent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub abandoned: Vec<IndexUpdateAbandonment>,
    /// Cleared generations retain the vector-space contract, never old vectors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty_space: Option<EmptyVectorSpace>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmptyVectorSpace {
    pub model_identity: String,
    pub dimensions: usize,
    pub document_context: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct IndexUpdateIntent {
    pub version: u32,
    pub old_index_binding: String,
    pub target_corpus_binding: String,
    pub retrieval_binding: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct IndexUpdateAbandonment {
    pub intent: IndexUpdateIntent,
    pub note: String,
}
impl IndexGeneration {
    pub(super) fn full(
        snapshot: CorpusSnapshot,
        index: Option<EmbeddingIndex>,
    ) -> Result<Self, RuntimeError> {
        let generation = Self {
            version: 1,
            snapshot,
            index,
            update: None,
            pending: None,
            abandoned: Vec::new(),
            empty_space: None,
        };
        generation.validate()?;
        Ok(generation)
    }
    pub fn validate(&self) -> Result<(), RuntimeError> {
        self.snapshot.validate()?;
        if self.version != 1 {
            return Err(config_error("unsupported index generation version"));
        }
        if self.abandoned.len() > 64
            || self.abandoned.iter().any(|record| {
                record.note.trim().is_empty()
                    || record.note.len() > 2048
                    || record.note.chars().any(char::is_control)
            })
        {
            return Err(config_error(
                "invalid or full incremental abandonment audit",
            ));
        }
        match &self.index {
            Some(index) => index.validate(&self.snapshot, &index.model_identity)?,
            None if !self.snapshot.chunks.is_empty() => {
                return Err(config_error("nonempty corpus generation has no index"))
            }
            None => {}
        }
        if let Some(space) = &self.empty_space {
            if self.index.is_some()
                || space.model_identity.trim().is_empty()
                || space.model_identity.len() > 4096
                || !(1..=4096).contains(&space.dimensions)
            {
                return Err(config_error("invalid cleared vector-space contract"));
            }
        }
        if let Some(receipt) = &self.update {
            if receipt.new_corpus_binding != fingerprint(&self.snapshot)?
                || receipt.new_index_binding != self.index.as_ref().map(fingerprint).transpose()?
                || receipt.index_absent != self.index.is_none()
            {
                return Err(config_error(
                    "incremental generation receipt binding differs",
                ));
            }
        }
        if let Some(intent) = &self.pending {
            if intent.version != 1
                || intent.target_corpus_binding.len() != 64
                || intent.retrieval_binding.len() != 64
                || self.basis_binding()?.as_ref() != Some(&intent.old_index_binding)
            {
                return Err(config_error("invalid pending incremental intent"));
            }
        }
        Ok(())
    }
    fn basis_binding(&self) -> Result<Option<String>, RuntimeError> {
        match &self.index {
            Some(index) => fingerprint(index).map(Some),
            None => self.empty_space.as_ref().map(fingerprint).transpose(),
        }
    }
}

#[derive(Serialize)]
#[serde(untagged)]
pub(super) enum StoredIndex {
    Legacy(EmbeddingIndex),
    Generation(Box<IndexGeneration>),
}
impl<'de> Deserialize<'de> for StoredIndex {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        if value.get("snapshot").is_some() || value.get("index").is_some() {
            serde_json::from_value(value)
                .map(Self::Generation)
                .map_err(serde::de::Error::custom)
        } else {
            serde_json::from_value(value)
                .map(Self::Legacy)
                .map_err(serde::de::Error::custom)
        }
    }
}
impl StoredIndex {
    pub(super) fn into_index(self) -> Result<Option<EmbeddingIndex>, RuntimeError> {
        match self {
            Self::Legacy(index) => Ok(Some(index)),
            Self::Generation(generation) => {
                generation.validate()?;
                Ok(generation.index)
            }
        }
    }
}

pub async fn update_index(
    config: &AppConfig,
    expected_revision: u64,
    expected_binding: &str,
) -> Result<Value, RuntimeError> {
    let stores = AppStores::open(config).await?;
    let result = update_with_stores(config, &stores, expected_revision, expected_binding).await;
    stores.close().await;
    result
}

/// Explicit zero-model storage migration. The old index must already bind the
/// complete current snapshot; no historic snapshot or vector is guessed.
pub async fn migrate_generation(
    config: &AppConfig,
    expected_revision: u64,
    expected_binding: &str,
) -> Result<Value, RuntimeError> {
    config.validate()?;
    if !config.retrieval.incremental_index || fingerprint(&config.retrieval)? != expected_binding {
        return Err(config_error(
            "explicit incremental policy and exact retrieval binding required for migration",
        ));
    }
    let stores = AppStores::open(config).await?;
    let result = async {
        let resources = Resources::new(config,&stores)?;
        let guard = resources.acquire().await?;
        let index = match resources.stored_index().await? {
            Some(StoredIndex::Legacy(index)) => index,
            _ => return Err(config_error("migration requires an existing legacy index; no overwrite of generations")),
        };
        let snapshot = stores.corpus.snapshot().await?;
        if snapshot.revision != expected_revision { return Err(RuntimeError::Conflict("corpus changed before migration".into())); }
        let cfg = config.retrieval.embedding.as_ref().ok_or_else(|| config_error("embedding identity required for migration"))?;
        validate_index_policy(&index,&config.retrieval)?;
        index.validate(&snapshot,&resources.model_identity(cfg)?)?;
        if index.document_context != config.retrieval.embedding_document_context { return Err(config_error("migration document context differs")); }
        let binding = fingerprint(&index)?;
        resources.save_generation(IndexGeneration::full(snapshot,Some(index))?,&guard).await?;
        Ok(json!({"migrated":true,"index_binding":binding,"model_calls":0,"legacy_rollback":"restore the independently retained pre-migration index and matching corpus/config/spend; never overwrite pending/audit state"}))
    }.await;
    stores.close().await;
    result
}

pub(in crate::runtime::app) async fn update_with_stores(
    config: &AppConfig,
    stores: &AppStores,
    expected_revision: u64,
    expected_binding: &str,
) -> Result<Value, RuntimeError> {
    config.validate()?;
    if !config.retrieval.incremental_index {
        return Err(config_error(
            "incremental_index must be explicitly enabled; no implicit storage migration",
        ));
    }
    if expected_binding != fingerprint(&config.retrieval)? {
        return Err(RuntimeError::Conflict(
            "retrieval configuration changed before incremental update".into(),
        ));
    }
    let cfg = config
        .retrieval
        .embedding
        .clone()
        .ok_or_else(|| config_error("embedding service not configured"))?;
    let resources = Resources::new(config, stores)?;
    let guard = resources.acquire().await?;
    let mut old=match resources.stored_index().await? {
        Some(StoredIndex::Generation(value))=>*value,
        Some(StoredIndex::Legacy(_))=>return Err(config_error("legacy index has no original corpus snapshot; explicit full build required before incremental update")),
        None=>return Err(config_error("no original index generation; explicitly build it first")),
    };
    old.validate()?;
    if old.pending.is_some() {
        return Err(config_error("incremental attempt pending/unknown; inspect and explicitly abandon or reconcile before a new paid attempt"));
    }
    let snapshot = stores.corpus.snapshot().await?;
    if snapshot.revision != expected_revision {
        return Err(RuntimeError::Conflict(
            "corpus changed before incremental update".into(),
        ));
    }
    if snapshot.revision < old.snapshot.revision
        || snapshot.revision == old.snapshot.revision
            && fingerprint(&snapshot)? != fingerprint(&old.snapshot)?
    {
        return Err(RuntimeError::Conflict(
            "incremental corpus revision regressed or collided".into(),
        ));
    }
    let dimensions = old
        .index
        .as_ref()
        .map(|index| index.dimensions)
        .or_else(|| old.empty_space.as_ref().map(|space| space.dimensions));
    let configured_limit = ann_point_limit(&config.retrieval).unwrap_or(10_000);
    if snapshot.chunks.len() > configured_limit
        || old
            .index
            .as_ref()
            .is_some_and(|index| index.version < 3 && snapshot.chunks.len() > 10_000)
        || dimensions.is_some_and(|d| d.saturating_mul(snapshot.chunks.len()) > 4_000_000)
    {
        return Err(config_error(
            "incremental generation exceeds known vector-space limits; no embedding dispatch",
        ));
    }
    // Preflight every possible changed batch before paying for the first one.
    for batch in snapshot.chunks.chunks(32) {
        let total = batch
            .iter()
            .try_fold(0usize, |n, c| {
                n.checked_add(
                    EmbeddingIndex::document_text(c, config.retrieval.embedding_document_context)
                        .len(),
                )
            })
            .ok_or_else(|| config_error("embedding input size overflow"))?;
        if total > cfg.max_input_bytes {
            return Err(config_error(
                "incremental embedding batch exceeds configured input bound",
            ));
        }
    }
    let model = MeteredEmbedding::new(cfg, resources.clone(), Some(&guard))?;
    if let Some(index) = &old.index {
        validate_index_policy(index, &config.retrieval)?;
        index.validate(&old.snapshot, &model.identity())?;
        if index.document_context != config.retrieval.embedding_document_context {
            return Err(config_error(
                "incremental document context changed; explicit rebuild required",
            ));
        }
        let previous = old
            .snapshot
            .chunks
            .iter()
            .map(|c| (&c.id, c))
            .collect::<std::collections::BTreeMap<_, _>>();
        let changed = snapshot
            .chunks
            .iter()
            .any(|c| previous.get(&c.id).is_none_or(|previous| **previous != *c));
        if changed {
            old.pending = Some(IndexUpdateIntent {
                version: 1,
                old_index_binding: fingerprint(index)?,
                target_corpus_binding: fingerprint(&snapshot)?,
                retrieval_binding: expected_binding.into(),
            });
            // Durable intent precedes MeteredEmbedding's own cost reservation.
            // Drop, cancellation or crash leaves this tombstone in place.
            resources.save_generation(old.clone(), &guard).await?;
        }
    }
    let prior_space = old
        .index
        .as_ref()
        .map(|index| EmptyVectorSpace {
            model_identity: index.model_identity.clone(),
            dimensions: index.dimensions,
            document_context: index.document_context,
        })
        .or_else(|| old.empty_space.clone());
    let update = match old.index {
        Some(index) => {
            if index.document_context != config.retrieval.embedding_document_context {
                return Err(config_error(
                    "incremental document context changed; explicit rebuild required",
                ));
            }
            index
                .update_incremental(&old.snapshot, &snapshot, &model)
                .await?
        }
        None => {
            let space = old.empty_space.as_ref().ok_or_else(|| config_error("empty legacy generation has no vector-space contract; explicit full build required"))?;
            if space.model_identity != model.identity()
                || space.document_context != config.retrieval.embedding_document_context
            {
                return Err(config_error(
                    "cleared vector-space contract changed; explicit rebuild required",
                ));
            }
            let basis = fingerprint(space)?;
            let next = if snapshot.chunks.is_empty() {
                None
            } else {
                old.pending = Some(IndexUpdateIntent {
                    version: 1,
                    old_index_binding: basis.clone(),
                    target_corpus_binding: fingerprint(&snapshot)?,
                    retrieval_binding: expected_binding.into(),
                });
                resources.save_generation(old.clone(), &guard).await?;
                let index = build_embedding_index(&snapshot, &model, &config.retrieval).await?;
                if index.dimensions != space.dimensions {
                    return Err(config_error(
                        "restored source vector dimensions changed; pending intent retained",
                    ));
                }
                Some(index)
            };
            rag::EmbeddingIndexUpdate {
                receipt: EmbeddingIndexUpdateReceipt {
                    version: 1,
                    old_corpus_binding: fingerprint(&old.snapshot)?,
                    new_corpus_binding: fingerprint(&snapshot)?,
                    old_index_binding: basis,
                    new_index_binding: next.as_ref().map(fingerprint).transpose()?,
                    model_identity: space.model_identity.clone(),
                    document_context: space.document_context,
                    reused: 0,
                    embedded: snapshot.chunks.len(),
                    removed: 0,
                    index_absent: next.is_none(),
                },
                index: next,
            }
        }
    };
    let current = stores.corpus.snapshot().await?;
    if fingerprint(&current)? != fingerprint(&snapshot)? {
        return Err(RuntimeError::Conflict("corpus changed during incremental update; previous generation retained and charges journaled".into()));
    }
    let receipt = update.receipt;
    let empty_space = if update.index.is_none() {
        prior_space
    } else {
        None
    };
    resources
        .save_generation(
            IndexGeneration {
                version: 1,
                snapshot,
                index: update.index,
                update: Some(receipt.clone()),
                pending: None,
                abandoned: old.abandoned,
                empty_space,
            },
            &guard,
        )
        .await?;
    Ok(
        json!({"corpus_revision":expected_revision,"receipt":receipt,"restart_required":!config.retrieval.live_index,"atomic_generation":true,"corpus_index_transaction":false}),
    )
}

/// A host acknowledges that the result of the old embedding attempt will not
/// be adopted. It does not refund unknown spending or dispatch a new request.
pub async fn abandon_update(
    config: &AppConfig,
    expected_revision: u64,
    intent_binding: &str,
    note: &str,
) -> Result<Value, RuntimeError> {
    if note.trim().is_empty() || note.len() > 2048 || note.chars().any(char::is_control) {
        return Err(config_error("bounded explicit operator note required"));
    }
    let stores = AppStores::open(config).await?;
    let result =
        abandon_with_stores(config, &stores, expected_revision, intent_binding, note).await;
    stores.close().await;
    result
}
pub(in crate::runtime::app) async fn abandon_with_stores(
    config: &AppConfig,
    stores: &AppStores,
    expected_revision: u64,
    intent_binding: &str,
    note: &str,
) -> Result<Value, RuntimeError> {
    if note.trim().is_empty() || note.len() > 2048 || note.chars().any(char::is_control) {
        return Err(config_error("bounded explicit operator note required"));
    }
    config.validate()?;
    let resources = Resources::new(config, stores)?;
    let guard = resources.acquire().await?;
    if stores.corpus.snapshot().await?.revision != expected_revision {
        return Err(RuntimeError::Conflict(
            "corpus changed before explicit abandonment".into(),
        ));
    }
    let mut generation = match resources.stored_index().await? {
        Some(StoredIndex::Generation(g)) => *g,
        _ => return Err(config_error("no incremental generation to reconcile")),
    };
    generation.validate()?;
    let intent = generation
        .pending
        .as_ref()
        .ok_or_else(|| config_error("no pending incremental update"))?;
    if fingerprint(intent)? != intent_binding {
        return Err(RuntimeError::Conflict(
            "pending update identity changed".into(),
        ));
    }
    if generation.abandoned.len() >= 64 {
        return Err(config_error(
            "incremental audit at capacity; archive and migrate explicitly, never truncate",
        ));
    }
    generation.abandoned.push(IndexUpdateAbandonment {
        intent: intent.clone(),
        note: note.into(),
    });
    generation.pending = None;
    resources.save_generation(generation, &guard).await?;
    Ok(
        json!({"abandoned_intent":intent_binding,"operator_note":note,"embedding_spend_unchanged":true,"network_dispatches":0,"next_attempt":"requires a fresh explicit update"}),
    )
}
