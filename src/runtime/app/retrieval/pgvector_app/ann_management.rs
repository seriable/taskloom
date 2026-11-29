//! Host-only ANN DDL management. Local SQL configurations use SQL object leases,
//! never a filesystem fallback. Pending operations admit exact reconciliation.
use super::*;
use rag::{PgvectorAnnChange, PgvectorAnnInspection, PgvectorAnnPlan};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    version: u32,
    target_binding: String,
    change_binding: String,
    change: PgvectorAnnChange,
    completed: Option<PgvectorAnnInspection>,
    rejected_before_commit: bool,
}
enum Guard {
    File { _lock: Lock, path: PathBuf },
    Sql(crate::runtime::database::SqlObjectLease),
}
impl Guard {
    async fn save(&self, value: &Intent) -> Result<(), RuntimeError> {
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
async fn read_intent(resources: &Resources) -> Result<Option<Intent>, RuntimeError> {
    match resources {
        Resources::File(root) => {
            let path = root.join("pgvector-ann-management.json");
            blocking(move || read_json(&path, INDEX_LIMIT)).await
        }
        Resources::Sql { objects, .. } => objects.load("pgvector-ann-management").await,
    }
}
async fn acquire_intent(resources: &Resources) -> Result<Guard, RuntimeError> {
    match resources {
        Resources::File(root) => {
            let root = root.clone();
            blocking(move || {
                Ok(Guard::File {
                    _lock: lock(&root, "pgvector-ann-management.lock")?,
                    path: root.join("pgvector-ann-management.json"),
                })
            })
            .await
        }
        Resources::Sql { objects, .. } => Ok(Guard::Sql(
            objects.acquire("pgvector-ann-management").await?,
        )),
    }
}
/// Explicit network inspection; index-status remains a cold local read.
pub async fn pgvector_ann_status(config: &AppConfig) -> Result<Value, RuntimeError> {
    inspect(config, None).await
}
/// Inspect an exact older generation/index, including retained DROP witnesses.
pub async fn pgvector_ann_inspect(
    config: &AppConfig,
    plan: &PgvectorAnnPlan,
) -> Result<Value, RuntimeError> {
    inspect(config, Some(plan)).await
}
async fn inspect(
    config: &AppConfig,
    plan: Option<&PgvectorAnnPlan>,
) -> Result<Value, RuntimeError> {
    config.validate()?;
    let stores = AppStores::open(config).await?;
    let result = async {
        let resources = Resources::new(config, &stores)?;
        let client = PgvectorClient::connect(target(config, &stores)?).await?;
        let work = async {
            let selected = match plan {
                Some(plan) => Some(plan.clone()),
                None => client.active().await?.filter(|a| a.points != 0).map(|a| client.ann_plan(&a)).transpose()?,
            };
            let inspection = match selected { Some(plan) => Some(client.inspect_ann(&plan).await?), None => None };
            Ok(json!({"inspection":inspection,"local_intent":read_intent(&resources).await?,"model_calls":0,"network_writes":false}))
        }.await;
        client.close().await; work
    }.await;
    stores.close().await;
    result
}
pub async fn manage_pgvector_ann(
    config: &AppConfig,
    change: &PgvectorAnnChange,
) -> Result<Value, RuntimeError> {
    management(config, change, false).await
}
pub async fn reconcile_pgvector_ann(
    config: &AppConfig,
    change: &PgvectorAnnChange,
) -> Result<Value, RuntimeError> {
    management(config, change, true).await
}
async fn management(
    config: &AppConfig,
    change: &PgvectorAnnChange,
    reconcile: bool,
) -> Result<Value, RuntimeError> {
    config.validate()?;
    let stores = AppStores::open(config).await?;
    let result = async {
        let resources = Resources::new(config, &stores)?;
        let index_guard = resources.acquire().await?;
        let guard = acquire_intent(&resources).await?;
        let target = target(config, &stores)?;
        if change.index.target_binding != target.binding()? { return Err(config_error("pgvector ANN management target changed")); }
        let binding = fingerprint(change)?;
        let previous = read_intent(&resources).await?;
        if let Some(prior) = &previous {
            if prior.version != 1 || prior.target_binding != target.binding()? || prior.change_binding != fingerprint(&prior.change)? {
                return Err(config_error("pgvector ANN intent identity changed; explicit investigation required"));
            }
            if prior.completed.is_none() && !prior.rejected_before_commit && (!reconcile || prior.change_binding != binding) {
                return Err(config_error("pgvector ANN pending/unknown; inspect and reconcile exact original change, never repeat DDL"));
            }
            if !reconcile && prior.change_binding == binding && prior.completed.is_some() {
                // Reuse the confirmed historical operation. Current index
                // presence is inspected separately and revalidated by queries.
                return Ok(json!({"intent":prior,"reused_confirmed_intent":true,"reconciled":false,"network_writes":false,"model_calls":0,"restart_required":true}));
            }
        }
        if reconcile && previous.as_ref().is_none_or(|p| p.change_binding != binding || p.rejected_before_commit) {
            return Err(config_error("pgvector ANN exact original intent required for reconciliation"));
        }
        let mut intent = Intent { version: 1, target_binding: target.binding()?, change_binding: binding,
            change: change.clone(), completed: None, rejected_before_commit: false };
        let client = PgvectorClient::connect(target).await?;
        let work = async {
            client.validate_ann_change(change)?;
            let observed = if reconcile {
                client.reconcile_ann_change(change).await?
            } else {
                // For creation the current local publication must already be
                // confirmed; no ANN creation can adopt a foreign generation.
                if change.operation == rag::PgvectorAnnOperation::Create {
                    let publication = read(&resources).await?.ok_or_else(|| config_error("pgvector publication required before ANN creation"))?;
                    if publication.target_binding != intent.target_binding || publication.active.as_ref() != Some(&change.index.active) {
                        return Err(config_error("pgvector ANN requires the exact confirmed local publication"));
                    }
                }
                guard.save(&intent).await?;
                guard.check().await?;
                if let BuildGuard::Sql(lease) = &index_guard { lease.verify_ownership().await?; }
                match client.change_ann(change).await {
                    Ok(result) => result,
                    Err(RuntimeError::Conflict(detail)) => {
                        intent.rejected_before_commit = true; guard.save(&intent).await?;
                        return Err(RuntimeError::Conflict(detail));
                    }
                    Err(error) => return Err(error),
                }
            };
            intent.completed = Some(observed);
            guard.check().await?;
            if let BuildGuard::Sql(lease) = &index_guard { lease.verify_ownership().await?; }
            guard.save(&intent).await?;
            Ok(json!({"intent":intent,"reconciled":reconcile,"network_writes":!reconcile,"model_calls":0,"restart_required":true}))
        }.await;
        client.close().await; work
    }.await;
    stores.close().await;
    result
}
