//! Explicit encrypted SQL browser state. No DDL, discovery, or network retries.
use super::{denied, hash, random, BrowserLoginConfig};
use crate::runtime::{
    app::oidc::OidcVerifier,
    database::{DatabaseNamespace, SqlDatabase, SqlObjectStore},
    RuntimeError,
};
use base64::Engine;
use ring::{
    aead,
    rand::{SecureRandom, SystemRandom},
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedBrowserLoginConfig {
    pub namespace: String,
    pub encryption_key_env: String,
    #[serde(default)]
    pub enable_refresh: bool,
}
impl SharedBrowserLoginConfig {
    /// Pure host configuration validation; does not read credentials or SQL.
    pub fn validate(&self) -> Result<(), RuntimeError> {
        DatabaseNamespace::new("_taskloom_browser", &self.namespace)?;
        if self.encryption_key_env.is_empty()
            || self.encryption_key_env.len() > 128
            || !self
                .encryption_key_env
                .bytes()
                .enumerate()
                .all(|(i, b)| b == b'_' || b.is_ascii_alphabetic() || i > 0 && b.is_ascii_digit())
        {
            return Err(invalid());
        }
        Ok(())
    }
}
impl std::fmt::Debug for SharedBrowserLoginConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedBrowserLoginConfig")
            .finish_non_exhaustive()
    }
}
#[derive(Clone)]
pub struct SqlBrowserSessionStore {
    objects: SqlObjectStore,
    record: String,
    binding: String,
    trust_binding: String,
    key_id: String,
    key: Arc<aead::LessSafeKey>,
    max_pending: usize,
    max_sessions: usize,
    pub(super) refresh: bool,
}
impl std::fmt::Debug for SqlBrowserSessionStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqlBrowserSessionStore")
            .finish_non_exhaustive()
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PendingMaterial {
    pub verifier: String,
    pub nonce: String,
    pub binding: String,
    pub expires_ms: i64,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SessionMaterial {
    pub bearer: String,
    pub token_id: String,
    pub user: String,
    pub csrf: String,
    pub subject: String,
    pub nonce: String,
    pub refresh_token: Option<String>,
    pub credential_expires_ms: i64,
    pub expires_ms: i64,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cipher {
    nonce: String,
    bytes: String,
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PendingState {
    Pending,
    ExchangeUnknown,
    Complete,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PendingRecord {
    state: PendingState,
    expires_ms: i64,
    payload: Cipher,
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SessionState {
    Active,
    RefreshUnknown,
    Revoked,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionRecord {
    state: SessionState,
    generation: u64,
    claim: Option<String>,
    expires_ms: i64,
    payload: Cipher,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    version: u32,
    binding: String,
    key_id: String,
    pending: BTreeMap<String, PendingRecord>,
    sessions: BTreeMap<String, SessionRecord>,
    key_revision: u64,
    jwks: Cipher,
}
impl SqlBrowserSessionStore {
    /// The caller must have explicitly migrated this database beforehand.
    pub async fn new(
        db: &SqlDatabase,
        configuration: &SharedBrowserLoginConfig,
        login: &BrowserLoginConfig,
        verifier: &OidcVerifier,
    ) -> Result<Self, RuntimeError> {
        configuration.validate()?;
        login.validate()?;
        if verifier.audience() != login.client_id {
            return Err(invalid());
        }
        let namespace = DatabaseNamespace::new("_taskloom_browser", &configuration.namespace)?;
        let encoded = std::env::var(&configuration.encryption_key_env).map_err(|_| invalid())?;
        let raw = base64::engine::general_purpose::STANDARD
            .decode(&encoded)
            .or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(&encoded))
            .map_err(|_| invalid())?;
        if raw.len() != 32 {
            return Err(invalid());
        }
        let key_id = hash(&hex::encode(&raw));
        let key = aead::LessSafeKey::new(
            aead::UnboundKey::new(&aead::AES_256_GCM, &raw).map_err(|_| invalid())?,
        );
        let trust_binding = verifier.trust_binding()?;
        let binding = crate::runtime::state::fingerprint(&(
            "sql-browser-v1",
            db.identity().await?,
            &configuration.namespace,
            login,
            &trust_binding,
            configuration.enable_refresh,
        ))?;
        let store = Self {
            objects: db.objects(namespace),
            record: format!("browser-{}", binding),
            binding,
            trust_binding,
            key_id,
            key: Arc::new(key),
            max_pending: login.max_pending,
            max_sessions: login.max_sessions,
            refresh: configuration.enable_refresh,
        };
        let (_, jwks) = verifier.approved_jwks()?;
        store.transition(jwks, |_| Ok(())).await?;
        store.approved_jwks().await?;
        Ok(store)
    }
    fn initial(&self, jwks: Value) -> Result<Catalog, RuntimeError> {
        Ok(Catalog {
            version: if jwks.is_null() { 0 } else { 1 },
            binding: self.binding.clone(),
            key_id: self.key_id.clone(),
            pending: BTreeMap::new(),
            sessions: BTreeMap::new(),
            key_revision: 0,
            jwks: self.seal("jwks", &self.record, 0, &jwks)?,
        })
    }
    fn validate(&self, catalog: &Catalog) -> Result<(), RuntimeError> {
        if catalog.version != 1
            || catalog.binding != self.binding
            || catalog.key_id != self.key_id
            || catalog.pending.len() > 8192
            || catalog.sessions.len() > 8192
            || catalog.sessions.values().any(|entry| entry.generation == 0)
            || serde_json::to_vec(catalog).map_err(|_| invalid())?.len() > 16 * 1024 * 1024
        {
            return Err(invalid());
        }
        Ok(())
    }
    async fn transition<R>(
        &self,
        jwks: Value,
        operation: impl FnOnce(&mut Catalog) -> Result<R, RuntimeError> + Send,
    ) -> Result<R, RuntimeError> {
        self.objects
            .modify(&self.record, self.initial(jwks)?, |catalog| {
                self.validate(catalog)?;
                let now = now_ms()?;
                catalog.pending.retain(|_, entry| entry.expires_ms > now);
                catalog.sessions.retain(|_, entry| entry.expires_ms > now);
                let result = operation(catalog)?;
                self.validate(catalog)?;
                Ok(result)
            })
            .await
    }
    async fn catalog(&self) -> Result<Catalog, RuntimeError> {
        let catalog = self.objects.load(&self.record).await?.ok_or_else(denied)?;
        self.validate(&catalog)?;
        Ok(catalog)
    }
    fn seal<T: Serialize>(
        &self,
        kind: &str,
        id: &str,
        generation: u64,
        value: &T,
    ) -> Result<Cipher, RuntimeError> {
        let mut bytes = serde_json::to_vec(value).map_err(|_| invalid())?;
        if bytes.len() > 64 * 1024 {
            return Err(invalid());
        }
        let mut nonce = [0; 12];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| invalid())?;
        let aad =
            serde_json::to_vec(&(&self.binding, kind, id, generation)).map_err(|_| invalid())?;
        self.key
            .seal_in_place_append_tag(
                aead::Nonce::assume_unique_for_key(nonce),
                aead::Aad::from(aad),
                &mut bytes,
            )
            .map_err(|_| invalid())?;
        Ok(Cipher {
            nonce: base64::engine::general_purpose::STANDARD.encode(nonce),
            bytes: base64::engine::general_purpose::STANDARD.encode(bytes),
        })
    }
    fn open<T: DeserializeOwned>(
        &self,
        kind: &str,
        id: &str,
        generation: u64,
        cipher: &Cipher,
    ) -> Result<T, RuntimeError> {
        let nonce = base64::engine::general_purpose::STANDARD
            .decode(&cipher.nonce)
            .map_err(|_| denied())?;
        let nonce: [u8; 12] = nonce.try_into().map_err(|_| denied())?;
        if cipher.bytes.len() > 96 * 1024 {
            return Err(denied());
        }
        let mut bytes = base64::engine::general_purpose::STANDARD
            .decode(&cipher.bytes)
            .map_err(|_| denied())?;
        let aad =
            serde_json::to_vec(&(&self.binding, kind, id, generation)).map_err(|_| denied())?;
        let plaintext = self
            .key
            .open_in_place(
                aead::Nonce::assume_unique_for_key(nonce),
                aead::Aad::from(aad),
                &mut bytes,
            )
            .map_err(|_| denied())?;
        serde_json::from_slice(plaintext).map_err(|_| denied())
    }
    pub(super) async fn begin(
        &self,
        id: &str,
        pending: PendingMaterial,
    ) -> Result<(), RuntimeError> {
        let payload = self.seal("pending", id, 0, &pending)?;
        self.transition(Value::Null, |catalog| {
            if catalog.pending.contains_key(id)
                || catalog.pending.len() >= 8192
                || catalog
                    .pending
                    .values()
                    .filter(|p| p.state != PendingState::Complete)
                    .count()
                    >= self.max_pending
            {
                return Err(capacity());
            }
            catalog.pending.insert(
                id.into(),
                PendingRecord {
                    state: PendingState::Pending,
                    expires_ms: pending.expires_ms,
                    payload,
                },
            );
            Ok(())
        })
        .await
    }
    pub(super) async fn consume(
        &self,
        id: &str,
        binding: &str,
    ) -> Result<PendingMaterial, RuntimeError> {
        self.transition(Value::Null, |catalog| {
            if catalog
                .sessions
                .values()
                .filter(|s| s.state != SessionState::Revoked)
                .count()
                + catalog
                    .pending
                    .values()
                    .filter(|p| p.state == PendingState::ExchangeUnknown)
                    .count()
                >= self.max_sessions
            {
                return Err(capacity());
            }
            let entry = catalog
                .pending
                .get_mut(id)
                .filter(|p| p.state == PendingState::Pending)
                .ok_or_else(denied)?;
            let pending: PendingMaterial = self.open("pending", id, 0, &entry.payload)?;
            if !super::same(&pending.binding, binding)
                || pending.expires_ms != entry.expires_ms
                || pending.expires_ms <= now_ms()?
            {
                return Err(denied());
            }
            // This SQL commit must acknowledge before any token POST is sent.
            entry.state = PendingState::ExchangeUnknown;
            entry.payload = self.seal("exchange_unknown", id, 0, &pending)?;
            Ok(pending)
        })
        .await
    }
    pub(super) async fn publish(
        &self,
        pending_id: &str,
        id: &str,
        session: SessionMaterial,
    ) -> Result<(), RuntimeError> {
        let payload = self.seal("session", id, 1, &session)?;
        self.transition(Value::Null, |catalog| {
            let pending = catalog
                .pending
                .get_mut(pending_id)
                .filter(|p| p.state == PendingState::ExchangeUnknown)
                .ok_or_else(denied)?;
            let material: PendingMaterial =
                self.open("exchange_unknown", pending_id, 0, &pending.payload)?;
            if material.expires_ms != pending.expires_ms || material.expires_ms <= now_ms()? {
                return Err(denied());
            }
            if catalog.sessions.contains_key(id)
                || catalog.sessions.len() >= 8192
                || catalog
                    .sessions
                    .values()
                    .filter(|s| s.state != SessionState::Revoked)
                    .count()
                    >= self.max_sessions
            {
                return Err(capacity());
            }
            pending.state = PendingState::Complete;
            pending.payload = self.seal("complete", pending_id, 0, &material)?;
            catalog.sessions.insert(
                id.into(),
                SessionRecord {
                    state: SessionState::Active,
                    generation: 1,
                    claim: None,
                    expires_ms: session.expires_ms,
                    payload,
                },
            );
            Ok(())
        })
        .await
    }
    pub(super) async fn session(
        &self,
        id: &str,
        allow_revoked: bool,
    ) -> Result<Option<(SessionMaterial, u64, bool)>, RuntimeError> {
        let catalog = self.catalog().await?;
        let Some(entry) = catalog
            .sessions
            .get(id)
            .filter(|s| s.expires_ms > now_ms().unwrap_or(i64::MAX))
        else {
            return Ok(None);
        };
        if !allow_revoked && entry.state != SessionState::Active {
            return Err(denied());
        }
        let material: SessionMaterial =
            self.open(&session_kind(entry), id, entry.generation, &entry.payload)?;
        if material.expires_ms != entry.expires_ms || material.expires_ms <= now_ms()? {
            return Err(denied());
        }
        Ok(Some((
            material,
            entry.generation,
            entry.state == SessionState::Active,
        )))
    }
    pub(super) async fn claim_refresh(
        &self,
        id: &str,
        generation: u64,
    ) -> Result<(SessionMaterial, String), RuntimeError> {
        if !self.refresh {
            return Err(denied());
        }
        self.transition(Value::Null, |catalog| {
            let entry = catalog
                .sessions
                .get_mut(id)
                .filter(|s| s.state == SessionState::Active && s.generation == generation)
                .ok_or_else(denied)?;
            let material: SessionMaterial =
                self.open(&session_kind(entry), id, generation, &entry.payload)?;
            if material.refresh_token.is_none()
                || material.expires_ms != entry.expires_ms
                || material.expires_ms <= now_ms()?
            {
                return Err(denied());
            }
            let claim = random();
            entry.state = SessionState::RefreshUnknown;
            entry.claim = Some(claim.clone());
            entry.payload = self.seal(&session_kind(entry), id, generation, &material)?;
            Ok((material, claim))
        })
        .await
    }
    pub(super) async fn finish_refresh(
        &self,
        id: &str,
        generation: u64,
        claim: &str,
        material: SessionMaterial,
    ) -> Result<(), RuntimeError> {
        let next = generation.checked_add(1).ok_or_else(invalid)?;
        let payload = self.seal("session", id, next, &material)?;
        self.transition(Value::Null, |catalog| {
            let entry = catalog
                .sessions
                .get_mut(id)
                .filter(|s| {
                    s.state == SessionState::RefreshUnknown
                        && s.generation == generation
                        && s.claim.as_deref() == Some(claim)
                })
                .ok_or_else(denied)?;
            let _: SessionMaterial =
                self.open(&session_kind(entry), id, generation, &entry.payload)?;
            *entry = SessionRecord {
                state: SessionState::Active,
                generation: next,
                claim: None,
                expires_ms: material.expires_ms,
                payload,
            };
            Ok(())
        })
        .await
    }
    /// Tombstone first; local-token revoke is a separate, explicitly completed
    /// identity transaction. A failed revoke never reopens this shared record.
    pub(super) async fn revoke(&self, id: &str) -> Result<SessionMaterial, RuntimeError> {
        self.transition(Value::Null, |catalog| {
            let entry = catalog.sessions.get_mut(id).ok_or_else(denied)?;
            let material: SessionMaterial =
                self.open(&session_kind(entry), id, entry.generation, &entry.payload)?;
            entry.state = SessionState::Revoked;
            entry.payload = self.seal(&session_kind(entry), id, entry.generation, &material)?;
            Ok(material)
        })
        .await
    }
    pub(super) async fn verifier(&self, base: &OidcVerifier) -> Result<OidcVerifier, RuntimeError> {
        if base.trust_binding()? != self.trust_binding {
            return Err(invalid());
        }
        base.with_jwks(self.approved_jwks().await?.1)
    }
    /// Host-reviewed shared key publication only. No network or issuer change.
    pub async fn approve_jwks(
        &self,
        base: &OidcVerifier,
        expected_revision: u64,
        jwks: Value,
    ) -> Result<u64, RuntimeError> {
        if base.trust_binding()? != self.trust_binding {
            return Err(invalid());
        }
        base.with_jwks(jwks.clone())?;
        let next = expected_revision.checked_add(1).ok_or_else(invalid)?;
        let payload = self.seal("jwks", &self.record, next, &jwks)?;
        self.transition(Value::Null, |catalog| {
            if catalog.key_revision != expected_revision {
                return Err(RuntimeError::Conflict(
                    "shared OIDC key revision changed".into(),
                ));
            }
            catalog.key_revision = next;
            catalog.jwks = payload;
            Ok(catalog.key_revision)
        })
        .await
    }
    pub async fn approved_jwks(&self) -> Result<(u64, Value), RuntimeError> {
        let catalog = self.catalog().await?;
        Ok((
            catalog.key_revision,
            self.open("jwks", &self.record, catalog.key_revision, &catalog.jwks)?,
        ))
    }
}
fn session_kind(entry: &SessionRecord) -> String {
    match entry.state {
        SessionState::Active => "session".into(),
        SessionState::Revoked => "revoked".into(),
        SessionState::RefreshUnknown => {
            format!("refresh_unknown:{}", entry.claim.as_deref().unwrap_or(""))
        }
    }
}
pub(super) fn now_ms() -> Result<i64, RuntimeError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .ok_or_else(denied)
}
fn invalid() -> RuntimeError {
    RuntimeError::Configuration(
        "encrypted browser SQL state/key/source configuration refused".into(),
    )
}
fn capacity() -> RuntimeError {
    RuntimeError::Conflict("shared browser login capacity reached".into())
}
