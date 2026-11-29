//! Explicit generation-bound ANN management. All catalog changes and their
//! operation witness commit together; inspection never retries DDL.
use super::*;

pub(super) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS public.taskloom_pgvector_ann_indexes(index_key TEXT PRIMARY KEY,plan_json JSONB NOT NULL,revision BIGINT NOT NULL,present BOOLEAN NOT NULL,index_oid BIGINT NOT NULL,catalog_definition TEXT NOT NULL,operation_binding TEXT NOT NULL)";
const LOCK: i64 = 8391338214922;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PgvectorAnnMetric {
    Cosine,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "method", rename_all = "snake_case", deny_unknown_fields)]
pub enum PgvectorAnnConfig {
    Hnsw {
        metric: PgvectorAnnMetric,
        m: u16,
        ef_construction: u16,
        ef_search: u16,
    },
    Ivfflat {
        metric: PgvectorAnnMetric,
        lists: u16,
        probes: u16,
    },
}
impl PgvectorAnnConfig {
    pub fn validate(&self) -> Result<(), RuntimeError> {
        let valid = match self {
            Self::Hnsw {
                m,
                ef_construction,
                ef_search,
                ..
            } => {
                (2..=100).contains(m)
                    && (4..=1000).contains(ef_construction)
                    && *ef_construction >= 2 * *m
                    && (1..=1000).contains(ef_search)
            }
            Self::Ivfflat { lists, probes, .. } => {
                (1..=32768).contains(lists) && (1..=32768).contains(probes) && probes <= lists
            }
        };
        if !valid {
            return Err(invalid("invalid bounded pgvector ANN parameters"));
        }
        Ok(())
    }
    fn method(&self) -> &'static str {
        match self {
            Self::Hnsw { .. } => "hnsw",
            Self::Ivfflat { .. } => "ivfflat",
        }
    }
    fn options(&self) -> String {
        match self {
            Self::Hnsw {
                m, ef_construction, ..
            } => format!("m = {m}, ef_construction = {ef_construction}"),
            Self::Ivfflat { lists, .. } => format!("lists = {lists}"),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PgvectorAnnPlan {
    pub version: u32,
    pub target_binding: String,
    pub active: PgvectorActive,
    pub policy: PgvectorAnnConfig,
    /// Generated lowercase hexadecimal identifier, never user SQL.
    pub index_name: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PgvectorAnnInspection {
    pub index: PgvectorAnnPlan,
    pub revision: u64,
    pub present: bool,
    /// Retained after a drop as an exact historical operation witness.
    pub recorded_oid: Option<u64>,
    pub catalog_definition: Option<String>,
    pub last_operation_binding: Option<String>,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PgvectorAnnOperation {
    Create,
    Drop,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PgvectorAnnChange {
    pub request_id: String,
    pub operation: PgvectorAnnOperation,
    pub index: PgvectorAnnPlan,
    /// Exact observed index revision/OID/definition; protects management ABA.
    pub expected: PgvectorAnnInspection,
}
impl PgvectorClient {
    pub fn ann_plan(&self, active: &PgvectorActive) -> Result<PgvectorAnnPlan, RuntimeError> {
        let policy = self
            .config
            .ann
            .clone()
            .ok_or_else(|| invalid("pgvector ANN must be explicitly configured"))?;
        policy.validate()?;
        if active.version != 1
            || active.revision == 0
            || active.points == 0
            || active.points > self.config.max_points
            || !(1..=2000).contains(&active.dimensions)
            || active.dimensions > self.config.max_dimensions
            || active.generation_binding.len() != 64
            || !active
                .generation_binding
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(invalid("invalid nonempty pgvector ANN generation"));
        }
        let target_binding = self.config.binding()?;
        let identity = fingerprint(&("pgvector-ann-index-v1", &target_binding, active, &policy))?;
        Ok(PgvectorAnnPlan {
            version: 1,
            target_binding,
            active: active.clone(),
            policy,
            index_name: format!("taskloom_ann_{}", &identity[..48]),
        })
    }
    fn validate_ann_plan(&self, plan: &PgvectorAnnPlan) -> Result<(), RuntimeError> {
        if &self.ann_plan(&plan.active)? != plan {
            return Err(invalid(
                "pgvector ANN plan differs from exact target/generation/policy",
            ));
        }
        Ok(())
    }
    pub fn validate_ann_change(&self, change: &PgvectorAnnChange) -> Result<(), RuntimeError> {
        self.validate_ann_plan(&change.index)?;
        if change.request_id.is_empty()
            || change.request_id.len() > 128
            || !change
                .request_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            || change.expected.index != change.index
            || change.expected.present == (change.operation == PgvectorAnnOperation::Create)
            || change.expected.revision >= i64::MAX as u64
        {
            return Err(invalid("invalid exact pgvector ANN management change"));
        }
        Ok(())
    }
    async fn ann_lock(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        exclusive: bool,
    ) -> Result<(), RuntimeError> {
        let statement = if exclusive {
            "SELECT pg_catalog.pg_advisory_xact_lock($1)"
        } else {
            "SELECT pg_catalog.pg_advisory_xact_lock_shared($1)"
        };
        sqlx::query(statement)
            .bind(LOCK)
            .execute(&mut **tx)
            .await
            .map_err(database_error)?;
        Ok(())
    }
    async fn physical_ann(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        plan: &PgvectorAnnPlan,
    ) -> Result<Option<(i64, String)>, RuntimeError> {
        let row = sqlx::query("SELECT c.oid::bigint AS oid,pg_catalog.pg_get_indexdef(c.oid) AS definition,i.indisvalid AND i.indisready AND NOT i.indisunique AND t.relname='taskloom_pgvector_points' AND tn.nspname='public' AS valid,a.amname FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace LEFT JOIN pg_catalog.pg_index i ON i.indexrelid=c.oid LEFT JOIN pg_catalog.pg_class t ON t.oid=i.indrelid LEFT JOIN pg_catalog.pg_namespace tn ON tn.oid=t.relnamespace LEFT JOIN pg_catalog.pg_am a ON a.oid=c.relam WHERE n.nspname='public' AND c.relname=$1")
            .bind(&plan.index_name).fetch_optional(&mut **tx).await.map_err(database_error)?;
        row.map(|r| {
            if r.try_get::<Option<bool>, _>("valid")
                .map_err(database_error)?
                != Some(true)
                || r.try_get::<String, _>("amname").map_err(database_error)? != plan.policy.method()
            {
                return Err(invalid(
                    "pgvector ANN physical index type/readiness differs",
                ));
            }
            Ok((
                r.try_get("oid").map_err(database_error)?,
                r.try_get("definition").map_err(database_error)?,
            ))
        })
        .transpose()
    }
    async fn read_ann(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        plan: &PgvectorAnnPlan,
    ) -> Result<PgvectorAnnInspection, RuntimeError> {
        let row = sqlx::query("SELECT plan_json,revision,present,index_oid,catalog_definition,operation_binding FROM public.taskloom_pgvector_ann_indexes WHERE index_key=$1")
            .bind(&plan.index_name).fetch_optional(&mut **tx).await.map_err(database_error)?;
        let physical = self.physical_ann(tx, plan).await?;
        let Some(row) = row else {
            if physical.is_some() {
                return Err(invalid(
                    "unmanaged same-name pgvector ANN index; adoption refused",
                ));
            }
            return Ok(PgvectorAnnInspection {
                index: plan.clone(),
                revision: 0,
                present: false,
                recorded_oid: None,
                catalog_definition: None,
                last_operation_binding: None,
            });
        };
        let value: serde_json::Value = row.try_get("plan_json").map_err(database_error)?;
        if value
            != serde_json::to_value(plan)
                .map_err(|_| invalid("invalid pgvector ANN plan serialization"))?
        {
            return Err(invalid(
                "pgvector ANN catalog target/generation/policy differs",
            ));
        }
        let revision: i64 = row.try_get("revision").map_err(database_error)?;
        let present: bool = row.try_get("present").map_err(database_error)?;
        let oid: i64 = row.try_get("index_oid").map_err(database_error)?;
        let definition: String = row.try_get("catalog_definition").map_err(database_error)?;
        if revision <= 0
            || oid <= 0
            || (present && physical.as_ref() != Some(&(oid, definition.clone())))
            || (!present && physical.is_some())
        {
            return Err(invalid(
                "pgvector ANN OID/definition/presence changed; exact management refused",
            ));
        }
        Ok(PgvectorAnnInspection {
            index: plan.clone(),
            revision: revision as u64,
            present,
            recorded_oid: Some(oid as u64),
            catalog_definition: Some(definition),
            last_operation_binding: Some(row.try_get("operation_binding").map_err(database_error)?),
        })
    }
    /// Read-only exact catalog inspection. Absent is not proof an earlier
    /// request was never dispatched; use the operation witness to reconcile.
    pub async fn inspect_ann(
        &self,
        plan: &PgvectorAnnPlan,
    ) -> Result<PgvectorAnnInspection, RuntimeError> {
        self.validate_ann_plan(plan)?;
        let work = async {
            let mut tx = self.pool.begin().await.map_err(database_error)?;
            self.limit(&mut tx).await?;
            self.ann_lock(&mut tx, false).await?;
            let result = self.read_ann(&mut tx, plan).await?;
            tx.commit().await.map_err(database_error)?;
            Ok(result)
        };
        tokio::time::timeout(Duration::from_millis(self.config.timeout_ms), work)
            .await
            .map_err(|_| uncertain())?
    }
    /// Explicit transactional DDL + operation witness, never called by query.
    /// Caller must persist intent before calling and must not retry unknowns.
    pub async fn change_ann(
        &self,
        change: &PgvectorAnnChange,
    ) -> Result<PgvectorAnnInspection, RuntimeError> {
        self.validate_ann_change(change)?;
        let operation_binding = fingerprint(change)?;
        let work = async {
            let mut tx = self.pool.begin().await.map_err(database_error)?;
            self.limit(&mut tx).await?;
            self.ann_lock(&mut tx, true).await?;
            if self.read_ann(&mut tx, &change.index).await? != change.expected {
                return Err(RuntimeError::Conflict(
                    "pgvector ANN exact management revision changed; no DDL repeated".into(),
                ));
            }
            let creating = change.operation == PgvectorAnnOperation::Create;
            if creating {
                // Keep explicit index maintenance in this backend, without
                // unbounded parallel-worker shared-memory requirements. This
                // is transaction-local, never a daemon/database setting.
                sqlx::query(
                    "SELECT pg_catalog.set_config('max_parallel_maintenance_workers','0',true)",
                )
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            }
            if creating
                && self.read_active(&mut tx, false).await?.as_ref() != Some(&change.index.active)
            {
                return Err(RuntimeError::Conflict(
                    "pgvector ANN create requires the exact active generation".into(),
                ));
            }
            let plan = &change.index;
            let (oid, definition) = if creating {
                // Only validated hexadecimal identity and bounded integer
                // dimensions/options enter SQL text; host names are bound.
                let sql = format!("CREATE INDEX {} ON public.taskloom_pgvector_points USING {} ((embedding::public.vector({})) public.vector_cosine_ops) WITH ({}) WHERE generation_binding = '{}'", plan.index_name, plan.policy.method(), plan.active.dimensions, plan.policy.options(), plan.active.generation_binding);
                sqlx::query(&sql)
                    .execute(&mut *tx)
                    .await
                    .map_err(database_error)?;
                self.physical_ann(&mut tx, plan)
                    .await?
                    .ok_or_else(|| invalid("pgvector ANN creation witness missing"))?
            } else {
                sqlx::query(&format!("DROP INDEX public.{}", plan.index_name))
                    .execute(&mut *tx)
                    .await
                    .map_err(database_error)?;
                (
                    change
                        .expected
                        .recorded_oid
                        .ok_or_else(|| invalid("missing original ANN OID"))?
                        as i64,
                    change
                        .expected
                        .catalog_definition
                        .clone()
                        .ok_or_else(|| invalid("missing original ANN definition"))?,
                )
            };
            sqlx::query("INSERT INTO public.taskloom_pgvector_ann_indexes(index_key,plan_json,revision,present,index_oid,catalog_definition,operation_binding) VALUES($1,$2,$3,$4,$5,$6,$7) ON CONFLICT(index_key) DO UPDATE SET plan_json=EXCLUDED.plan_json,revision=EXCLUDED.revision,present=EXCLUDED.present,index_oid=EXCLUDED.index_oid,catalog_definition=EXCLUDED.catalog_definition,operation_binding=EXCLUDED.operation_binding")
                .bind(&plan.index_name).bind(serde_json::to_value(plan).map_err(|_| invalid("invalid ANN plan"))?).bind((change.expected.revision + 1) as i64).bind(creating).bind(oid).bind(&definition).bind(&operation_binding).execute(&mut *tx).await.map_err(database_error)?;
            let result = self.read_ann(&mut tx, plan).await?;
            tx.commit().await.map_err(|_| uncertain())?;
            Ok(result)
        };
        tokio::time::timeout(Duration::from_millis(self.config.timeout_ms), work)
            .await
            .map_err(|_| uncertain())?
    }
    /// Require the original operation's committed catalog witness. Initial
    /// absence, even after a lost response, never authorizes another DDL call.
    pub async fn reconcile_ann_change(
        &self,
        change: &PgvectorAnnChange,
    ) -> Result<PgvectorAnnInspection, RuntimeError> {
        self.validate_ann_change(change)?;
        let result = self.inspect_ann(&change.index).await?;
        if result.last_operation_binding.as_ref() != Some(&fingerprint(change)?)
            || result.revision != change.expected.revision + 1
            || result.present != (change.operation == PgvectorAnnOperation::Create)
        {
            return Err(RuntimeError::Conflict(
                "pgvector ANN original committed operation not proven; retain pending, no retry"
                    .into(),
            ));
        }
        Ok(result)
    }
    pub(super) async fn ann_search(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        active: &PgvectorActive,
        vector: String,
        top_k: usize,
    ) -> Result<Vec<sqlx::postgres::PgRow>, RuntimeError> {
        let plan = self.ann_plan(active)?;
        self.ann_lock(tx, false).await?;
        if !self.read_ann(tx, &plan).await?.present {
            return Err(invalid("pgvector ANN index missing before query"));
        }
        let (setting, value) = match &plan.policy {
            PgvectorAnnConfig::Hnsw { ef_search, .. } => ("hnsw.ef_search", *ef_search),
            PgvectorAnnConfig::Ivfflat { probes, .. } => ("ivfflat.probes", *probes),
        };
        sqlx::query("SELECT pg_catalog.set_config($1,$2,true),pg_catalog.set_config('enable_seqscan','off',true)")
            .bind(setting).bind(value.to_string()).execute(&mut **tx).await.map_err(database_error)?;
        let sql = format!("SELECT chunk_id,1.0-distance AS score FROM (SELECT namespace,index_name,chunk_id,(embedding::public.vector({d})) OPERATOR(public.<=>) $1::public.vector({d}) AS distance FROM public.taskloom_pgvector_points WHERE generation_binding='{g}' ORDER BY (embedding::public.vector({d})) OPERATOR(public.<=>) $1::public.vector({d}) LIMIT $4) AS candidates WHERE namespace=$2 AND index_name=$3 ORDER BY distance,chunk_id",d=active.dimensions,g=active.generation_binding);
        sqlx::query(&sql)
            .bind(vector)
            .bind(&self.config.namespace)
            .bind(&self.config.index_name)
            .bind(top_k as i64)
            .fetch_all(&mut **tx)
            .await
            .map_err(database_error)
    }
}
