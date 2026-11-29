//! Explicit PostgreSQL/pgvector generations. Remote data supplies identifiers
//! and scores only; the immutable local corpus remains the evidence authority.
use super::{
    invalid, CorpusSnapshot, EmbeddingIndex, EmbeddingModel, RetrievalQuery, Retriever, ScoredChunk,
};
use crate::runtime::{state::fingerprint, RuntimeError};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use sqlx::{
    postgres::{PgConnectOptions, PgPoolOptions},
    ConnectOptions, PgPool, Postgres, Row, Transaction,
};
use std::{collections::BTreeSet, str::FromStr, sync::Arc, time::Duration};

mod ann;
pub use ann::{
    PgvectorAnnChange, PgvectorAnnConfig, PgvectorAnnInspection, PgvectorAnnMetric,
    PgvectorAnnOperation, PgvectorAnnPlan,
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PgvectorConfig {
    pub url_env: String,
    pub namespace: String,
    pub index_name: String,
    pub timeout_ms: u64,
    pub max_connections: u32,
    pub max_points: usize,
    pub max_dimensions: usize,
    /// Explicit approximate search. Omitted preserves the exact v1 identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ann: Option<PgvectorAnnConfig>,
}
impl PgvectorConfig {
    pub fn validate(&self) -> Result<(), RuntimeError> {
        if self.url_env.is_empty()
            || self.url_env.len() > 128
            || !self
                .url_env
                .bytes()
                .enumerate()
                .all(|(i, b)| b == b'_' || b.is_ascii_alphabetic() || i > 0 && b.is_ascii_digit())
            || self.namespace.trim().is_empty()
            || self.namespace.len() > 1024
            || self.namespace.chars().any(char::is_control)
            || self.index_name.trim().is_empty()
            || self.index_name.len() > 256
            || self.index_name.chars().any(char::is_control)
            || !(100..=120000).contains(&self.timeout_ms)
            || !(1..=16).contains(&self.max_connections)
            || !(1..=if self.ann.is_some() { 100_000 } else { 10_000 }).contains(&self.max_points)
            || !(1..=4096).contains(&self.max_dimensions)
        {
            return Err(invalid(
                "invalid fixed pgvector source, scope or resource bounds",
            ));
        }
        if let Some(ann) = &self.ann {
            ann.validate()?;
        }
        Ok(())
    }
    pub fn binding(&self) -> Result<String, RuntimeError> {
        self.validate()?;
        fingerprint(&("pgvector-target-v1", self))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PgvectorActive {
    pub version: u32,
    pub revision: u64,
    pub generation_binding: String,
    pub corpus_binding: String,
    pub index_binding: Option<String>,
    pub model_identity: String,
    pub dimensions: usize,
    pub points: usize,
}
/// Constructed only by a successful commit or explicit exact reconciliation.
#[derive(Clone, Debug)]
pub struct PgvectorPublishReceipt {
    target_binding: String,
    active: PgvectorActive,
}
impl PgvectorPublishReceipt {
    pub fn active(&self) -> &PgvectorActive {
        &self.active
    }
    pub fn target_binding(&self) -> &str {
        &self.target_binding
    }
}
#[derive(Clone)]
pub struct PgvectorClient {
    config: PgvectorConfig,
    pool: PgPool,
}
impl std::fmt::Debug for PgvectorClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PgvectorClient")
            .field("target_binding", &self.config.binding().ok())
            .finish_non_exhaustive()
    }
}
fn database_error(_: sqlx::Error) -> RuntimeError {
    RuntimeError::Storage(
        "pgvector database operation failed; inspect the selected database privately".into(),
    )
}
fn uncertain() -> RuntimeError {
    RuntimeError::Storage("pgvector operation timed out or commit acknowledgement is unknown; inspect active generation and explicitly reconcile, never automatically repeat publication".into())
}
fn vector_text(values: &[f32], dimensions: usize) -> Result<String, RuntimeError> {
    if values.len() != dimensions
        || dimensions == 0
        || values.iter().any(|v| !v.is_finite())
        || values.iter().all(|v| *v == 0.0)
    {
        return Err(invalid(
            "invalid pgvector query dimensions, finite values or norm",
        ));
    }
    Ok(format!(
        "[{}]",
        values
            .iter()
            .map(f32::to_string)
            .collect::<Vec<_>>()
            .join(",")
    ))
}
impl PgvectorClient {
    /// Resolve only the selected credential variable and connect. No DDL or
    /// extension installation occurs. SQL/credential error bodies are redacted.
    pub async fn connect(config: PgvectorConfig) -> Result<Self, RuntimeError> {
        config.validate()?;
        let dsn = std::env::var(&config.url_env).map_err(|_| {
            invalid("explicit pgvector credential environment variable is unavailable")
        })?;
        if !(dsn.starts_with("postgres://") || dsn.starts_with("postgresql://")) {
            return Err(invalid(
                "pgvector requires an explicit PostgreSQL connection URL",
            ));
        }
        let options = PgConnectOptions::from_str(&dsn)
            .map_err(|_| invalid("invalid private pgvector connection URL"))?
            .disable_statement_logging();
        let pool = PgPoolOptions::new()
            .max_connections(config.max_connections)
            .acquire_timeout(Duration::from_millis(config.timeout_ms))
            .connect_with(options)
            .await
            .map_err(database_error)?;
        Ok(Self { config, pool })
    }
    /// Host-owned existing pool; no credentials are discovered and no DDL runs.
    pub fn with_pool(config: PgvectorConfig, pool: PgPool) -> Result<Self, RuntimeError> {
        config.validate()?;
        Ok(Self { config, pool })
    }
    pub fn config(&self) -> &PgvectorConfig {
        &self.config
    }
    pub async fn close(&self) {
        self.pool.close().await;
    }
    /// Explicit schema bootstrap. The deployment operator must separately
    /// authorize/install pgvector in public. Never calls CREATE EXTENSION.
    pub async fn bootstrap(&self) -> Result<(), RuntimeError> {
        let work = async {
            let mut tx = self.pool.begin().await.map_err(database_error)?;
            self.limit(&mut tx).await?;
            sqlx::query("SELECT pg_catalog.pg_advisory_xact_lock(8391338214921)")
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
            let installed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_catalog.pg_extension e JOIN pg_catalog.pg_namespace n ON n.oid=e.extnamespace WHERE e.extname='vector' AND n.nspname='public')").fetch_one(&mut *tx).await.map_err(database_error)?;
            if !installed {
                return Err(invalid("public pgvector extension must be explicitly installed by the deployment operator before table bootstrap"));
            }
            for statement in [
                "CREATE TABLE IF NOT EXISTS public.taskloom_pgvector_generations(namespace TEXT NOT NULL,index_name TEXT NOT NULL,binding TEXT NOT NULL,version INTEGER NOT NULL,target_binding TEXT NOT NULL,corpus_binding TEXT NOT NULL,index_binding TEXT,model_identity TEXT NOT NULL,dimensions INTEGER NOT NULL,points INTEGER NOT NULL,PRIMARY KEY(namespace,index_name,binding))",
                "CREATE TABLE IF NOT EXISTS public.taskloom_pgvector_points(namespace TEXT NOT NULL,index_name TEXT NOT NULL,generation_binding TEXT NOT NULL,chunk_id TEXT NOT NULL,embedding public.vector NOT NULL,PRIMARY KEY(namespace,index_name,generation_binding,chunk_id),FOREIGN KEY(namespace,index_name,generation_binding) REFERENCES public.taskloom_pgvector_generations(namespace,index_name,binding) ON DELETE CASCADE)",
                "CREATE TABLE IF NOT EXISTS public.taskloom_pgvector_active(namespace TEXT NOT NULL,index_name TEXT NOT NULL,version INTEGER NOT NULL,target_binding TEXT NOT NULL,revision BIGINT NOT NULL,generation_binding TEXT,PRIMARY KEY(namespace,index_name),FOREIGN KEY(namespace,index_name,generation_binding) REFERENCES public.taskloom_pgvector_generations(namespace,index_name,binding))",
                ann::SCHEMA,
            ] { sqlx::query(statement).execute(&mut *tx).await.map_err(database_error)?; }
            tx.commit().await.map_err(database_error)
        };
        tokio::time::timeout(Duration::from_millis(self.config.timeout_ms), work)
            .await
            .map_err(|_| uncertain())?
    }
    async fn limit(&self, tx: &mut Transaction<'_, Postgres>) -> Result<(), RuntimeError> {
        sqlx::query("SELECT pg_catalog.set_config('statement_timeout',$1,true),pg_catalog.set_config('lock_timeout',$1,true)").bind(format!("{}ms",self.config.timeout_ms)).execute(&mut **tx).await.map_err(database_error)?;
        Ok(())
    }
    fn plan(
        &self,
        snapshot: &CorpusSnapshot,
        index: Option<&EmbeddingIndex>,
        model: &str,
    ) -> Result<PgvectorActive, RuntimeError> {
        snapshot.validate()?;
        if model.trim().is_empty()
            || model.len() > 4096
            || model.chars().any(char::is_control)
            || snapshot.chunks.len() > self.config.max_points
        {
            return Err(invalid(
                "pgvector publication exceeds model or point bounds",
            ));
        }
        let (index_binding, dimensions) = match index {
            Some(index) => {
                index.validate(snapshot, model)?;
                if index.version >= 3 && self.config.ann.is_none() {
                    return Err(invalid("explicit ANN local index format cannot be adopted by an exact pgvector target"));
                }
                if index.dimensions > self.config.max_dimensions {
                    return Err(invalid("pgvector index dimensions exceed configured limit"));
                }
                if self.config.ann.is_some() && index.dimensions > 2000 {
                    return Err(invalid(
                        "pgvector ANN vector dimensions must not exceed 2000",
                    ));
                }
                (Some(fingerprint(index)?), index.dimensions)
            }
            None if snapshot.chunks.is_empty() => (None, 0),
            None => {
                return Err(invalid(
                    "pgvector nonempty publication requires the complete original local index",
                ))
            }
        };
        let corpus_binding = fingerprint(snapshot)?;
        let generation_binding = fingerprint(&(
            "pgvector-generation-v1",
            self.config.binding()?,
            &corpus_binding,
            &index_binding,
            model,
            dimensions,
        ))?;
        Ok(PgvectorActive {
            version: 1,
            revision: 0,
            generation_binding,
            corpus_binding,
            index_binding,
            model_identity: model.into(),
            dimensions,
            points: snapshot.chunks.len(),
        })
    }
    pub fn generation_binding(
        &self,
        snapshot: &CorpusSnapshot,
        index: Option<&EmbeddingIndex>,
        model: &str,
    ) -> Result<String, RuntimeError> {
        Ok(self.plan(snapshot, index, model)?.generation_binding)
    }
    async fn read_active(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        exclusive: bool,
    ) -> Result<Option<PgvectorActive>, RuntimeError> {
        let sql = if exclusive {
            "SELECT a.version,a.target_binding,a.revision,a.generation_binding,g.corpus_binding,g.index_binding,g.model_identity,g.dimensions,g.points,g.version AS generation_version,g.target_binding AS generation_target FROM public.taskloom_pgvector_active a LEFT JOIN public.taskloom_pgvector_generations g ON g.namespace=a.namespace AND g.index_name=a.index_name AND g.binding=a.generation_binding WHERE a.namespace=$1 AND a.index_name=$2 FOR UPDATE OF a"
        } else {
            "SELECT a.version,a.target_binding,a.revision,a.generation_binding,g.corpus_binding,g.index_binding,g.model_identity,g.dimensions,g.points,g.version AS generation_version,g.target_binding AS generation_target FROM public.taskloom_pgvector_active a LEFT JOIN public.taskloom_pgvector_generations g ON g.namespace=a.namespace AND g.index_name=a.index_name AND g.binding=a.generation_binding WHERE a.namespace=$1 AND a.index_name=$2 FOR SHARE OF a"
        };
        let row = sqlx::query(sql)
            .bind(&self.config.namespace)
            .bind(&self.config.index_name)
            .fetch_optional(&mut **tx)
            .await
            .map_err(database_error)?;
        let Some(row) = row else {
            return Ok(None);
        };
        if row.try_get::<i32, _>("version").map_err(database_error)? != 1
            || row
                .try_get::<String, _>("target_binding")
                .map_err(database_error)?
                != self.config.binding()?
        {
            return Err(invalid(
                "pgvector active source configuration/version changed",
            ));
        }
        let binding: Option<String> = row.try_get("generation_binding").map_err(database_error)?;
        let revision: i64 = row.try_get("revision").map_err(database_error)?;
        let Some(generation_binding) = binding else {
            if revision != 0 {
                return Err(invalid("invalid pgvector empty active pointer"));
            }
            return Ok(None);
        };
        let dimensions: i32 = row.try_get("dimensions").map_err(database_error)?;
        let points: i32 = row.try_get("points").map_err(database_error)?;
        if revision <= 0
            || dimensions < 0
            || points < 0
            || dimensions as usize > self.config.max_dimensions
            || points as usize > self.config.max_points
            || (dimensions == 0) != (points == 0)
            || row
                .try_get::<i32, _>("generation_version")
                .map_err(database_error)?
                != 1
            || row
                .try_get::<String, _>("generation_target")
                .map_err(database_error)?
                != self.config.binding()?
        {
            return Err(invalid(
                "invalid pgvector active generation bounds or identity",
            ));
        }
        Ok(Some(PgvectorActive {
            version: 1,
            revision: revision as u64,
            generation_binding,
            corpus_binding: row.try_get("corpus_binding").map_err(database_error)?,
            index_binding: row.try_get("index_binding").map_err(database_error)?,
            model_identity: row.try_get("model_identity").map_err(database_error)?,
            dimensions: dimensions as usize,
            points: points as usize,
        }))
    }
    pub async fn active(&self) -> Result<Option<PgvectorActive>, RuntimeError> {
        let work = async {
            let mut tx = self.pool.begin().await.map_err(database_error)?;
            self.limit(&mut tx).await?;
            let active = self.read_active(&mut tx, false).await?;
            tx.commit().await.map_err(database_error)?;
            Ok(active)
        };
        tokio::time::timeout(Duration::from_millis(self.config.timeout_ms), work)
            .await
            .map_err(|_| uncertain())?
    }
    /// One complete generation and the monotonically revised active pointer
    /// commit in a single transaction. expected=None means first publication.
    /// Repeating after an unknown commit is forbidden; reconcile explicitly.
    pub async fn publish(
        &self,
        snapshot: &CorpusSnapshot,
        index: Option<&EmbeddingIndex>,
        model: &str,
        expected: Option<&PgvectorActive>,
    ) -> Result<PgvectorPublishReceipt, RuntimeError> {
        let mut planned = self.plan(snapshot, index, model)?;
        let target = self.config.binding()?;
        let work = async {
            let mut tx = self.pool.begin().await.map_err(database_error)?;
            self.limit(&mut tx).await?;
            sqlx::query("INSERT INTO public.taskloom_pgvector_active(namespace,index_name,version,target_binding,revision,generation_binding) VALUES($1,$2,1,$3,0,NULL) ON CONFLICT(namespace,index_name) DO NOTHING").bind(&self.config.namespace).bind(&self.config.index_name).bind(&target).execute(&mut *tx).await.map_err(database_error)?;
            let current = self.read_active(&mut tx, true).await?;
            if current.as_ref() != expected {
                return Err(RuntimeError::Conflict(
                    "pgvector active generation/revision changed; publication not repeated".into(),
                ));
            }
            planned.revision = current
                .as_ref()
                .map_or(Some(1), |v| v.revision.checked_add(1))
                .filter(|v| *v <= i64::MAX as u64)
                .ok_or_else(|| invalid("pgvector revision exhausted"))?;
            // Same generation can be explicitly republished, but never changes
            // an existing generation's vectors. Check immutable metadata first.
            let exists:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM public.taskloom_pgvector_generations WHERE namespace=$1 AND index_name=$2 AND binding=$3)").bind(&self.config.namespace).bind(&self.config.index_name).bind(&planned.generation_binding).fetch_one(&mut *tx).await.map_err(database_error)?;
            if exists {
                let mut stored = current.clone().ok_or_else(|| {
                    invalid("orphan pgvector generation requires explicit operator investigation")
                })?;
                stored.revision = planned.revision;
                if stored != planned {
                    return Err(invalid("existing pgvector generation metadata differs from the complete local publication"));
                }
            } else {
                sqlx::query("INSERT INTO public.taskloom_pgvector_generations(namespace,index_name,binding,version,target_binding,corpus_binding,index_binding,model_identity,dimensions,points) VALUES($1,$2,$3,1,$4,$5,$6,$7,$8,$9)").bind(&self.config.namespace).bind(&self.config.index_name).bind(&planned.generation_binding).bind(&target).bind(&planned.corpus_binding).bind(&planned.index_binding).bind(&planned.model_identity).bind(planned.dimensions as i32).bind(planned.points as i32).execute(&mut *tx).await.map_err(database_error)?;
                if let Some(index) = index {
                    for batch in snapshot.chunks.chunks(128) {
                        let ids = batch.iter().map(|v| v.id.clone()).collect::<Vec<_>>();
                        let vectors = batch
                            .iter()
                            .map(|v| vector_text(&index.vectors[&v.id], index.dimensions))
                            .collect::<Result<Vec<_>, _>>()?;
                        sqlx::query("INSERT INTO public.taskloom_pgvector_points(namespace,index_name,generation_binding,chunk_id,embedding) SELECT $1,$2,$3,b.chunk_id,b.embedding::public.vector FROM UNNEST($4::text[],$5::text[]) AS b(chunk_id,embedding)").bind(&self.config.namespace).bind(&self.config.index_name).bind(&planned.generation_binding).bind(ids).bind(vectors).execute(&mut *tx).await.map_err(database_error)?;
                    }
                }
            }
            sqlx::query("UPDATE public.taskloom_pgvector_active SET revision=$1,generation_binding=$2 WHERE namespace=$3 AND index_name=$4").bind(planned.revision as i64).bind(&planned.generation_binding).bind(&self.config.namespace).bind(&self.config.index_name).execute(&mut *tx).await.map_err(database_error)?;
            // Retain the active tombstone on clear; never reset revision/ABA.
            sqlx::query("DELETE FROM public.taskloom_pgvector_generations WHERE namespace=$1 AND index_name=$2 AND binding<>$3").bind(&self.config.namespace).bind(&self.config.index_name).bind(&planned.generation_binding).execute(&mut *tx).await.map_err(database_error)?;
            tx.commit().await.map_err(|_| uncertain())?;
            Ok(PgvectorPublishReceipt {
                target_binding: target,
                active: planned,
            })
        };
        tokio::time::timeout(Duration::from_millis(self.config.timeout_ms), work)
            .await
            .map_err(|_| uncertain())?
    }
    fn validate_local(
        &self,
        snapshot: &CorpusSnapshot,
        index: Option<&EmbeddingIndex>,
        active: &PgvectorActive,
    ) -> Result<(), RuntimeError> {
        let mut planned = self.plan(snapshot, index, &active.model_identity)?;
        planned.revision = active.revision;
        if active.revision == 0 || &planned != active {
            return Err(invalid(
                "pgvector receipt differs from the exact local corpus/index/model generation",
            ));
        }
        Ok(())
    }
    pub async fn verify_active(
        &self,
        snapshot: &CorpusSnapshot,
        index: Option<&EmbeddingIndex>,
        expected: &PgvectorActive,
    ) -> Result<(), RuntimeError> {
        self.validate_local(snapshot, index, expected)?;
        if self.active().await?.as_ref() != Some(expected) {
            return Err(RuntimeError::Conflict(
                "pgvector active generation changed; stale reader refused".into(),
            ));
        }
        if self.config.ann.is_some() && expected.points != 0 {
            let plan = self.ann_plan(expected)?;
            if !self.inspect_ann(&plan).await?.present {
                return Err(invalid(
                    "pgvector ANN index must be explicitly created before embedding",
                ));
            }
        }
        Ok(())
    }
    /// Resolve a lost commit ACK by exact read-back. This never publishes,
    /// embeds, alters source text or adopts another model/index generation.
    pub async fn reconcile(
        &self,
        snapshot: &CorpusSnapshot,
        index: Option<&EmbeddingIndex>,
        model: &str,
        planned_binding: &str,
    ) -> Result<PgvectorPublishReceipt, RuntimeError> {
        let planned = self.plan(snapshot, index, model)?;
        if planned.generation_binding != planned_binding {
            return Err(invalid(
                "pgvector reconciliation target differs from the original plan",
            ));
        }
        let active = self
            .active()
            .await?
            .ok_or_else(|| invalid("no committed pgvector generation to reconcile"))?;
        self.validate_local(snapshot, index, &active)?;
        if active.generation_binding != planned_binding {
            return Err(RuntimeError::Conflict(
                "pgvector reconciliation found a different generation".into(),
            ));
        }
        Ok(PgvectorPublishReceipt {
            target_binding: self.config.binding()?,
            active,
        })
    }
    pub async fn search(
        &self,
        snapshot: &CorpusSnapshot,
        index: Option<&EmbeddingIndex>,
        expected: &PgvectorActive,
        vector: &[f32],
        top_k: usize,
        min_score: f64,
    ) -> Result<Vec<ScoredChunk>, RuntimeError> {
        self.validate_local(snapshot, index, expected)?;
        if !(1..=20).contains(&top_k) || !min_score.is_finite() || !(0.0..=1.0).contains(&min_score)
        {
            return Err(invalid("pgvector query bounds or cosine threshold invalid"));
        }
        if snapshot.chunks.is_empty() {
            self.verify_active(snapshot, index, expected).await?;
            return Ok(Vec::new());
        }
        let vector = vector_text(vector, expected.dimensions)?;
        let work = async {
            let mut tx = self.pool.begin().await.map_err(database_error)?;
            self.limit(&mut tx).await?;
            if self.read_active(&mut tx, false).await?.as_ref() != Some(expected) {
                return Err(RuntimeError::Conflict(
                    "pgvector active generation changed before query".into(),
                ));
            }
            let rows = if self.config.ann.is_some() {
                self.ann_search(&mut tx, expected, vector, top_k).await?
            } else {
                // An opt-in ANN index for another reader must never silently
                // turn the default exact contract into approximate search.
                sqlx::query("SELECT chunk_id,1.0-(embedding OPERATOR(public.<=>) $1::public.vector) AS score FROM public.taskloom_pgvector_points WHERE namespace=$2 AND index_name=$3 AND generation_binding=$4 ORDER BY (embedding OPERATOR(public.<=>) $1::public.vector)+0.0,chunk_id LIMIT $5").bind(vector).bind(&self.config.namespace).bind(&self.config.index_name).bind(&expected.generation_binding).bind(top_k as i64).fetch_all(&mut *tx).await.map_err(database_error)?
            };
            let ids = snapshot
                .chunks
                .iter()
                .map(|v| v.id.as_str())
                .collect::<BTreeSet<_>>();
            let mut seen = BTreeSet::new();
            let mut result = Vec::new();
            for row in rows {
                let id: String = row.try_get("chunk_id").map_err(database_error)?;
                let score: f64 = row.try_get("score").map_err(database_error)?;
                if !ids.contains(id.as_str())
                    || !seen.insert(id.clone())
                    || !score.is_finite()
                    || !(-1.000001..=1.000001).contains(&score)
                {
                    return Err(invalid(
                        "pgvector returned unknown/duplicate IDs or invalid cosine scores",
                    ));
                }
                if score > 0.0 && score >= min_score {
                    result.push(ScoredChunk {
                        chunk_id: id,
                        score: score.min(1.0),
                    });
                }
            }
            tx.commit().await.map_err(database_error)?;
            Ok(result)
        };
        tokio::time::timeout(Duration::from_millis(self.config.timeout_ms), work)
            .await
            .map_err(|_| uncertain())?
    }
}

pub struct PgvectorRetriever {
    client: Arc<PgvectorClient>,
    receipt: PgvectorPublishReceipt,
    index: Option<EmbeddingIndex>,
    model: Arc<dyn EmbeddingModel>,
    min_score: f64,
}
impl PgvectorRetriever {
    pub fn new(
        client: Arc<PgvectorClient>,
        receipt: PgvectorPublishReceipt,
        model: Arc<dyn EmbeddingModel>,
        snapshot: &CorpusSnapshot,
        index: Option<EmbeddingIndex>,
        min_score: f64,
    ) -> Result<Self, RuntimeError> {
        client.validate_local(snapshot, index.as_ref(), receipt.active())?;
        if receipt.target_binding != client.config.binding()?
            || receipt.active.model_identity != model.identity()
            || !min_score.is_finite()
            || !(0.0..=1.0).contains(&min_score)
        {
            return Err(invalid(
                "pgvector retriever source/model/threshold differs from publication receipt",
            ));
        }
        Ok(Self {
            client,
            receipt,
            index,
            model,
            min_score,
        })
    }
}
impl Retriever for PgvectorRetriever {
    fn identity(&self) -> Option<String> {
        fingerprint(&(
            "pgvector-retriever-v1",
            &self.receipt.target_binding,
            self.receipt.active(),
            self.min_score,
        ))
        .ok()
    }
    fn retrieve<'a>(
        &'a self,
        snapshot: &'a CorpusSnapshot,
        query: &'a RetrievalQuery,
    ) -> BoxFuture<'a, Result<Vec<ScoredChunk>, RuntimeError>> {
        Box::pin(async move {
            query.validate()?;
            self.client
                .verify_active(snapshot, self.index.as_ref(), self.receipt.active())
                .await?;
            if snapshot.chunks.is_empty() {
                return Ok(Vec::new());
            }
            if self.model.identity() != self.receipt.active.model_identity {
                return Err(invalid(
                    "pgvector embedding model identity changed before dispatch",
                ));
            }
            let batch = self.model.embed(std::slice::from_ref(&query.text)).await?;
            if batch.identity != self.receipt.active.model_identity
                || self.model.identity() != self.receipt.active.model_identity
                || batch.vectors.len() != 1
            {
                return Err(invalid("pgvector query embedding identity/count changed"));
            }
            self.client
                .search(
                    snapshot,
                    self.index.as_ref(),
                    self.receipt.active(),
                    &batch.vectors[0],
                    query.top_k,
                    self.min_score,
                )
                .await
        })
    }
}
