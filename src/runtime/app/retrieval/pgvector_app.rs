//! Trusted host publication with durable intent before remote SQL commit.
use super::*;
use rag::{PgvectorActive, PgvectorClient, PgvectorConfig, PgvectorPublishReceipt};
mod ann_management;
pub use ann_management::{
    manage_pgvector_ann, pgvector_ann_inspect, pgvector_ann_status, reconcile_pgvector_ann,
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PgvectorPublicationPlan {
    pub expected_revision: u64,
    pub retrieval_binding: String,
    pub index_binding: Option<String>,
    pub expected_active: Option<PgvectorActive>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Publication {
    version: u32,
    target_binding: String,
    plan_binding: String,
    generation_binding: String,
    model_identity: String,
    /// None is a pending/unknown remote outcome, never permission to retry.
    active: Option<PgvectorActive>,
    expected_revision: u64,
    /// A confirmed CAS refusal never reached commit. It is not an unknown
    /// publication and cannot poison all later explicitly reviewed plans.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    rejected_before_commit: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    rejected_plans: Vec<RejectedPlan>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RejectedPlan {
    plan_binding: String,
    generation_binding: String,
    expected_revision: u64,
}
enum PublicationGuard {
    File { _lock: Lock, path: PathBuf },
    Sql(crate::runtime::database::SqlObjectLease),
}
impl PublicationGuard {
    async fn save(&self, value: &Publication) -> Result<(), RuntimeError> {
        match self {
            Self::File { path, .. } => {
                let path = path.clone();
                let value = value.clone();
                blocking(move || atomic_write(&path, &value, INDEX_LIMIT)).await
            }
            Self::Sql(lease) => lease.save(value).await,
        }
    }
    async fn check(&self) -> Result<(), RuntimeError> {
        match self {
            Self::File { .. } => Ok(()),
            Self::Sql(lease) => lease.verify_ownership().await,
        }
    }
}
fn target(config: &AppConfig, stores: &AppStores) -> Result<PgvectorConfig, RuntimeError> {
    let mut target = config
        .retrieval
        .pgvector
        .clone()
        .ok_or_else(|| config_error("explicit pgvector target required"))?;
    target.validate()?;
    target.namespace = format!(
        "app-pgvector-v1:{}",
        fingerprint(&(&target.namespace, stores.identity()))?
    );
    Ok(target)
}
async fn read(resources: &Resources) -> Result<Option<Publication>, RuntimeError> {
    match resources {
        Resources::File(root) => {
            let path = root.join("pgvector-publication.json");
            blocking(move || read_json(&path, INDEX_LIMIT)).await
        }
        Resources::Sql { objects, .. } => objects.load("pgvector-publication").await,
    }
}
async fn acquire(resources: &Resources) -> Result<PublicationGuard, RuntimeError> {
    match resources {
        Resources::File(root) => {
            let root = root.clone();
            blocking(move || {
                Ok(PublicationGuard::File {
                    _lock: lock(&root, "pgvector-publication.lock")?,
                    path: root.join("pgvector-publication.json"),
                })
            })
            .await
        }
        Resources::Sql { objects, .. } => Ok(PublicationGuard::Sql(
            objects.acquire("pgvector-publication").await?,
        )),
    }
}
fn model_identity(config: &AppConfig, resources: &Resources) -> Result<String, RuntimeError> {
    resources.model_identity(
        config
            .retrieval
            .embedding
            .as_ref()
            .ok_or_else(|| config_error("pgvector embedding config required"))?,
    )
}
async fn local(
    config: &AppConfig,
    stores: &AppStores,
    resources: &Resources,
    plan: &PgvectorPublicationPlan,
) -> Result<(rag::CorpusSnapshot, Option<EmbeddingIndex>, String), RuntimeError> {
    if fingerprint(&config.retrieval)? != plan.retrieval_binding {
        return Err(RuntimeError::Conflict(
            "pgvector retrieval policy changed".into(),
        ));
    }
    let snapshot = stores.corpus.snapshot().await?;
    let index = resources.index().await?;
    if snapshot.revision != plan.expected_revision
        || index.as_ref().map(fingerprint).transpose()? != plan.index_binding
    {
        return Err(RuntimeError::Conflict(
            "pgvector corpus/index changed before publication".into(),
        ));
    }
    if let Some(StoredIndex::Generation(g)) = resources.stored_index().await? {
        g.validate()?;
        if g.pending.is_some() || fingerprint(&g.snapshot)? != fingerprint(&snapshot)? {
            return Err(config_error(
                "pgvector requires a complete current local generation",
            ));
        }
    }
    let model = model_identity(config, resources)?;
    if let Some(index) = &index {
        index.validate(&snapshot, &model)?;
    } else if !snapshot.chunks.is_empty() {
        return Err(config_error("nonempty corpus has no local index"));
    }
    Ok((snapshot, index, model))
}
pub async fn pgvector_bootstrap(config: &AppConfig) -> Result<Value, RuntimeError> {
    config.validate()?;
    let stores = AppStores::open(config).await?;
    let result = async {
        let client = PgvectorClient::connect(target(config, &stores)?).await?;
        let result = client.bootstrap().await;
        client.close().await;
        result?;
        Ok(json!({"tables_bootstrapped":true,"extension_installed":false,"model_calls":0}))
    }
    .await;
    stores.close().await;
    result
}
/// Explicit network inspection. Ordinary index_status stays cold.
pub async fn pgvector_status(config: &AppConfig) -> Result<Value, RuntimeError> {
    config.validate()?;
    let stores = AppStores::open(config).await?;
    let result = async {
        let resources = Resources::new(config, &stores)?;
        let target = target(config, &stores)?;
        let client = PgvectorClient::connect(target.clone()).await?;
        let active = client.active().await; client.close().await;
        Ok(json!({"target_binding":target.binding()?,"active":active?,"local_publication":read(&resources).await?,"model_calls":0}))
    }.await;
    stores.close().await;
    result
}
pub async fn publish_pgvector(
    config: &AppConfig,
    plan: &PgvectorPublicationPlan,
) -> Result<Value, RuntimeError> {
    publication(config, plan, false).await
}
pub async fn reconcile_pgvector(
    config: &AppConfig,
    plan: &PgvectorPublicationPlan,
) -> Result<Value, RuntimeError> {
    publication(config, plan, true).await
}
async fn publication(
    config: &AppConfig,
    plan: &PgvectorPublicationPlan,
    reconcile: bool,
) -> Result<Value, RuntimeError> {
    config.validate()?;
    let stores = AppStores::open(config).await?;
    let result = async {
        let resources = Resources::new(config, &stores)?;
        let _index_guard = resources.acquire().await?;
        let guard = acquire(&resources).await?;
        let (snapshot, index, model) = local(config, &stores, &resources, plan).await?;
        let target = target(config, &stores)?;
        let client = PgvectorClient::connect(target.clone()).await?;
        let work = async {
            let binding = client.generation_binding(&snapshot, index.as_ref(), &model)?;
            let plan_binding = fingerprint(plan)?;
            let mut state = Publication { version:1, target_binding:target.binding()?, plan_binding:plan_binding.clone(),
                generation_binding:binding.clone(), model_identity:model.clone(), active:None,
                rejected_before_commit:false,
                rejected_plans:Vec::new(),
                expected_revision:plan.expected_active.as_ref().map_or(Ok(1), |a| a.revision.checked_add(1).ok_or_else(|| config_error("pgvector revision overflow")))? };
            let previous = read(&resources).await?;
            if let Some(previous) = &previous {
                if previous.rejected_plans.len()>64 || previous.rejected_plans.iter().any(|r|r.plan_binding.len()!=64 || r.generation_binding.len()!=64 || r.expected_revision==0) {return Err(config_error("invalid pgvector rejected-plan audit"));}
                if !reconcile && previous.rejected_plans.len()==64 {return Err(config_error("pgvector rejected-plan audit is full; explicit archival/migration required"));}
                state.rejected_plans=previous.rejected_plans.clone();
                if previous.version != 1 || previous.target_binding != state.target_binding {
                    return Err(config_error("pgvector publication target/version changed; explicit migration required"));
                }
                if previous.active.is_none() && !previous.rejected_before_commit && (!reconcile || previous.plan_binding != plan_binding || previous.generation_binding != binding) {
                    return Err(config_error("pgvector outcome pending/unknown; exact original plan reconciliation required, no automatic repeat"));
                }
            }
            let receipt = if reconcile {
                let previous = previous.ok_or_else(|| config_error("no original pgvector publication intent"))?;
                if previous.rejected_before_commit {return Err(config_error("pgvector original attempt was rejected before commit; review a fresh explicit publication plan"));}
                if previous.plan_binding != plan_binding || previous.generation_binding != binding {
                    return Err(RuntimeError::Conflict("pgvector original publication plan differs".into()));
                }
                let receipt = client.reconcile(&snapshot, index.as_ref(), &model, &binding).await?;
                if receipt.active().revision != previous.expected_revision {
                    return Err(RuntimeError::Conflict("pgvector revision differs from original attempt (including ABA)".into()));
                }
                state = previous; receipt
            } else {
                guard.save(&state).await?; // Durable intent before remote mutation.
                guard.check().await?;
                if let BuildGuard::Sql(lease) = &_index_guard { lease.verify_ownership().await?; }
                match client.publish(&snapshot, index.as_ref(), &model, plan.expected_active.as_ref()).await {
                    Ok(receipt)=>receipt,
                    Err(RuntimeError::Conflict(detail))=>{
                        state.rejected_before_commit=true;
                        state.rejected_plans.push(RejectedPlan{plan_binding:state.plan_binding.clone(),generation_binding:state.generation_binding.clone(),expected_revision:state.expected_revision});
                        guard.save(&state).await?;
                        return Err(RuntimeError::Conflict(detail));
                    }
                    Err(error)=>return Err(error),
                }
            };
            state.active = Some(receipt.active().clone());
            guard.save(&state).await?;
            Ok(json!({"publication":state,"reconciled":reconcile,"network_writes":!reconcile,"restart_required":true}))
        }.await;
        client.close().await; work
    }.await;
    stores.close().await;
    result
}
pub(super) async fn configured(
    config: &AppConfig,
    stores: &AppStores,
    resources: Resources,
    lexical: Arc<dyn Retriever>,
) -> Result<Arc<dyn Retriever>, RuntimeError> {
    let snapshot = stores.corpus.snapshot().await?;
    let index = resources.index().await?;
    let model = model_identity(config, &resources)?;
    let state = read(&resources)
        .await?
        .ok_or_else(|| config_error("pgvector not explicitly published"))?;
    let active = state.active.ok_or_else(|| {
        config_error("pgvector publication pending/unknown; reconcile exact original plan")
    })?;
    let target = target(config, stores)?;
    if state.version != 1
        || state.target_binding != target.binding()?
        || state.model_identity != model
    {
        return Err(config_error(
            "pgvector publication source/model binding differs",
        ));
    }
    let client = Arc::new(PgvectorClient::connect(target).await?);
    let receipt: PgvectorPublishReceipt = client
        .reconcile(&snapshot, index.as_ref(), &model, &state.generation_binding)
        .await?;
    if receipt.active() != &active {
        return Err(RuntimeError::Conflict(
            "pgvector active revision changed after publication".into(),
        ));
    }
    let embedding = config
        .retrieval
        .embedding
        .clone()
        .expect("validated embedding");
    let model = Arc::new(MeteredEmbedding::new(embedding, resources, None)?);
    let vector = Arc::new(rag::PgvectorRetriever::new(
        client,
        receipt,
        model,
        &snapshot,
        index,
        config.retrieval.semantic_min_score,
    )?);
    constrain_identifiers(
        config,
        Arc::new(
            HybridRetriever::new(lexical, vector)
                .with_fusion(
                    config.retrieval.lexical_weight,
                    config.retrieval.semantic_weight,
                    config.retrieval.rank_constant,
                    config.retrieval.candidate_k,
                )?
                .with_semantic_gate(config.retrieval.require_semantic_match)?,
        ),
    )
}
