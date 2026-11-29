//! Explicit identity exchanges. Cached credentials are process-local and never
//! persisted into a run, emitted into diagnostics, or selected by fallback.
use super::*;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AwsSource {
    Environment,
    SharedFile { path: PathBuf, profile: String },
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum TokenFileFormat {
    #[default]
    Text,
    Json {
        field: String,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum SubjectTokenSource {
    File {
        path: PathBuf,
        #[serde(default)]
        format: TokenFileFormat,
    },
    Environment {
        variable: String,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GoogleImpersonation {
    pub service_account: String,
    #[serde(default)]
    pub endpoint: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum EntraCredential {
    ClientSecretEnvironment {
        variable: String,
    },
    FederatedAssertion {
        source: SubjectTokenSource,
        issuer: String,
        audience: String,
    },
}
impl NativeAuthConfig {
    /// Pure inventory of explicitly referenced environment variable names.
    /// Optional AWS_SESSION_TOKEN is listed without inspecting its presence.
    pub fn environment_names(&self) -> std::collections::BTreeSet<String> {
        let mut names = std::collections::BTreeSet::new();
        let mut aws = |enabled: bool| {
            if enabled {
                for name in [
                    "AWS_ACCESS_KEY_ID",
                    "AWS_SECRET_ACCESS_KEY",
                    "AWS_SESSION_TOKEN",
                ] {
                    names.insert(name.to_owned());
                }
            }
        };
        match self {
            Self::AwsEnvironment { .. } => aws(true),
            Self::AwsAssumeRole {
                source,
                external_id_env,
                ..
            } => {
                aws(matches!(source, AwsSource::Environment));
                if let Some(name) = external_id_env {
                    names.insert(name.clone());
                }
            }
            Self::VertexAdcEnvironment => {
                names.insert("GOOGLE_APPLICATION_CREDENTIALS".to_owned());
            }
            Self::GoogleExternalAccount {
                subject_token_source: SubjectTokenSource::Environment { variable },
                ..
            } => {
                names.insert(variable.clone());
            }
            Self::AzureEntra {
                credential: EntraCredential::ClientSecretEnvironment { variable },
                ..
            } => {
                names.insert(variable.clone());
            }
            Self::AzureEntra {
                credential:
                    EntraCredential::FederatedAssertion {
                        source: SubjectTokenSource::Environment { variable },
                        ..
                    },
                ..
            } => {
                names.insert(variable.clone());
            }
            _ => {}
        }
        names
    }
    /// Explicitly import a standard file-based external_account ADC document.
    /// This reads the selected file once; the resulting source/authority is a
    /// frozen configuration snapshot, not an ambient ADC discovery mechanism.
    /// Cloud STS verifies the subject JWT signature. Local issuer/audience
    /// checks only prevent routing a token to an unintended identity exchange.
    pub fn google_external_account_from_adc(
        path: impl AsRef<std::path::Path>,
        subject_issuer: impl Into<String>,
        subject_audience: impl Into<String>,
    ) -> Result<Self, ModelError> {
        let bytes = bounded_file(path.as_ref())?;
        let value: Value = serde_json::from_slice(&bytes)
            .map_err(|_| invalid("invalid external-account ADC JSON"))?;
        let field = |name: &str| {
            value
                .get(name)
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("external-account ADC lacks a required field"))
        };
        if field("type")? != "external_account"
            || field("subject_token_type")? != "urn:ietf:params:oauth:token-type:jwt"
        {
            return Err(invalid(
                "external-account ADC supports JWT workload subject tokens only",
            ));
        }
        let source = value
            .get("credential_source")
            .and_then(Value::as_object)
            .ok_or_else(|| {
                invalid("external-account ADC requires an explicit file credential_source")
            })?;
        if source
            .keys()
            .any(|k| !matches!(k.as_str(), "file" | "format"))
        {
            return Err(invalid("external-account ADC URL, executable, environment and metadata sources are not enabled"));
        }
        let source_path = source
            .get("file")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("external-account ADC requires an explicit subject file"))?;
        let format=match source.get("format") {
            None=>TokenFileFormat::Text,
            Some(format)=>match format.get("type").and_then(Value::as_str) {
                Some("text")=>TokenFileFormat::Text,
                Some("json")=>TokenFileFormat::Json{field:format.get("subject_token_field_name").and_then(Value::as_str).ok_or_else(||invalid("external-account ADC JSON format requires subject_token_field_name"))?.to_owned()},
                _=>return Err(invalid("unsupported external-account ADC subject format")),
            }
        };
        let impersonation = match value.get("service_account_impersonation_url") {
            Some(Value::String(uri)) => {
                let url = Url::parse(uri)
                    .map_err(|_| invalid("invalid external-account impersonation URL"))?;
                let account = url
                    .path()
                    .strip_prefix("/v1/projects/-/serviceAccounts/")
                    .and_then(|v| v.strip_suffix(":generateAccessToken"))
                    .ok_or_else(|| {
                        invalid(
                            "external-account impersonation path lacks an exact service account",
                        )
                    })?;
                Some(GoogleImpersonation {
                    service_account: account.to_owned(),
                    endpoint: Some(uri.clone()),
                })
            }
            None => None,
            _ => return Err(invalid("invalid external-account impersonation field")),
        };
        let config = Self::GoogleExternalAccount {
            audience: field("audience")?.to_owned(),
            subject_issuer: subject_issuer.into(),
            subject_audience: subject_audience.into(),
            subject_token_source: SubjectTokenSource::File {
                path: PathBuf::from(source_path),
                format,
            },
            token_endpoint: Some(field("token_url")?.to_owned()),
            impersonation,
        };
        config.validate()?;
        Ok(config)
    }
}
#[derive(Default)]
pub(super) struct ExpandedCache {
    aws: Option<CachedAws>,
    sso: Option<CachedSso>,
    oauth: Option<CachedToken>,
}
struct CachedAws {
    fingerprint: [u8; 32],
    keys: AwsKeys,
    expires: i64,
}
struct CachedSso {
    fingerprint: [u8; 32],
    access: String,
    refresh: Option<String>,
    expires: i64,
}

fn env_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .enumerate()
            .all(|(i, b)| b == b'_' || b.is_ascii_alphabetic() || i > 0 && b.is_ascii_digit())
}
fn safe_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_+=,.@-".contains(&b))
}
fn account(value: &str) -> bool {
    value.len() == 12 && value.bytes().all(|b| b.is_ascii_digit())
}
fn guid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}
fn issuer(value: &str) -> bool {
    Url::parse(value).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none()
            && url.query().is_none()
    })
}
fn role_parts(role: &str) -> Result<(&str, &str, &str), ModelError> {
    let parts = role.split(':').collect::<Vec<_>>();
    if parts.len() != 6
        || parts[0] != "arn"
        || !matches!(parts[1], "aws" | "aws-cn" | "aws-us-gov")
        || parts[2] != "iam"
        || !parts[3].is_empty()
        || !account(parts[4])
        || !parts[5].starts_with("role/")
    {
        return Err(invalid("explicit IAM role ARN is invalid"));
    }
    let name = parts[5].strip_prefix("role/").unwrap();
    if name.split('/').any(|part| !safe_identifier(part)) {
        return Err(invalid("explicit IAM role path is invalid"));
    }
    Ok((parts[1], parts[4], name.rsplit('/').next().unwrap()))
}
fn endpoint(value: Option<&str>, default: &str) -> Result<Url, ModelError> {
    let approved =
        Url::parse(default).map_err(|_| invalid("invalid built-in authentication endpoint"))?;
    let url = Url::parse(value.unwrap_or(default))
        .map_err(|_| invalid("invalid explicit authentication endpoint"))?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !matches!(url.scheme(), "https" | "http")
        || (!loopback(&url) && url != approved)
    {
        return Err(invalid("authentication endpoint must be the exact approved cloud endpoint or explicit loopback fixture"));
    }
    Ok(url)
}
fn source_validate(source: &SubjectTokenSource) -> Result<(), ModelError> {
    match source {
        SubjectTokenSource::Environment { variable } if !env_name(variable) => Err(invalid(
            "invalid explicit subject-token environment variable",
        )),
        SubjectTokenSource::File { path, .. } if path.as_os_str().is_empty() => {
            Err(invalid("explicit subject-token path is empty"))
        }
        SubjectTokenSource::File {
            format: TokenFileFormat::Json { field },
            ..
        } if field.is_empty() || field.len() > 128 => {
            Err(invalid("explicit subject-token JSON field is invalid"))
        }
        _ => Ok(()),
    }
}
fn google_audience(value: &str) -> bool {
    let Some(value) = value.strip_prefix("//iam.googleapis.com/") else {
        return false;
    };
    let p = value.split('/').collect::<Vec<_>>();
    p.len() == 8
        && p[0] == "projects"
        && !p[1].is_empty()
        && p[1].bytes().all(|b| b.is_ascii_digit())
        && p[2] == "locations"
        && p[3] == "global"
        && p[4] == "workloadIdentityPools"
        && safe_identifier(p[5])
        && p[6] == "providers"
        && safe_identifier(p[7])
}
pub(super) fn validate_config(config: &NativeAuthConfig) -> Result<(), ModelError> {
    match config {
        NativeAuthConfig::AwsAssumeRole {
            region,
            role_arn,
            session_name,
            source,
            external_id_env,
            sts_endpoint,
        } => {
            if !region_valid(region)
                || session_name.len() < 2
                || session_name.len() > 64
                || !safe_identifier(session_name)
                || external_id_env.as_ref().is_some_and(|v| !env_name(v))
            {
                return Err(invalid(
                    "invalid explicit STS region, session or external-id source",
                ));
            }
            let (partition, _, _) = role_parts(role_arn)?;
            let suffix = if partition == "aws-cn" {
                "amazonaws.com.cn"
            } else {
                "amazonaws.com"
            };
            endpoint(
                sts_endpoint.as_deref(),
                &format!("https://sts.{region}.{suffix}/"),
            )?;
            if let AwsSource::SharedFile { path, profile } = source {
                NativeAuthConfig::AwsSharedFile {
                    region: region.clone(),
                    path: path.clone(),
                    profile: profile.clone(),
                }
                .validate()?;
            }
        }
        NativeAuthConfig::AwsSso {
            region,
            sso_region,
            account_id,
            role_name,
            start_url,
            token_file,
            portal_endpoint,
            oidc_endpoint,
        } => {
            if !region_valid(region)
                || !region_valid(sso_region)
                || !account(account_id)
                || !safe_identifier(role_name)
                || !issuer(start_url)
                || token_file.as_os_str().is_empty()
            {
                return Err(invalid(
                    "invalid explicit AWS SSO account, role, region or source",
                ));
            }
            endpoint(
                portal_endpoint.as_deref(),
                &format!("https://portal.sso.{sso_region}.amazonaws.com/federation/credentials"),
            )?;
            endpoint(
                oidc_endpoint.as_deref(),
                &format!("https://oidc.{sso_region}.amazonaws.com/token"),
            )?;
        }
        NativeAuthConfig::GoogleExternalAccount {
            audience,
            subject_issuer,
            subject_audience,
            subject_token_source,
            token_endpoint,
            impersonation,
        } => {
            if !google_audience(audience)
                || !issuer(subject_issuer)
                || !valid_secret(subject_audience)
            {
                return Err(invalid(
                    "invalid explicit Google workload audience or subject identity binding",
                ));
            }
            source_validate(subject_token_source)?;
            endpoint(
                token_endpoint.as_deref(),
                "https://sts.googleapis.com/v1/token",
            )?;
            if let Some(config) = impersonation {
                if !config.service_account.ends_with(".iam.gserviceaccount.com")
                    || !config.service_account.contains('@')
                    || config
                        .service_account
                        .bytes()
                        .any(|b| !b.is_ascii_alphanumeric() && !b"@.-_".contains(&b))
                {
                    return Err(invalid(
                        "invalid explicit Google impersonation service account",
                    ));
                }
                endpoint(config.endpoint.as_deref(),&format!("https://iamcredentials.googleapis.com/v1/projects/-/serviceAccounts/{}:generateAccessToken",config.service_account))?;
            }
        }
        NativeAuthConfig::AzureEntra {
            tenant_id,
            client_id,
            resource_host,
            credential,
            token_endpoint,
        } => {
            if !guid(tenant_id)
                || !guid(client_id)
                || !resource_host.ends_with(".openai.azure.com")
                || resource_host.len() > 256
                || resource_host
                    .bytes()
                    .any(|b| !b.is_ascii_lowercase() && !b.is_ascii_digit() && !b".-".contains(&b))
            {
                return Err(invalid("Entra requires explicit tenant/client GUIDs and an exact Azure OpenAI resource host"));
            }
            endpoint(
                token_endpoint.as_deref(),
                &format!("https://login.microsoftonline.com/{tenant_id}/oauth2/v2.0/token"),
            )?;
            match credential {
                EntraCredential::ClientSecretEnvironment { variable } if !env_name(variable) => {
                    return Err(invalid(
                        "invalid explicit Entra client-secret environment variable",
                    ))
                }
                EntraCredential::FederatedAssertion {
                    source,
                    issuer: subject_issuer,
                    audience,
                } => {
                    source_validate(source)?;
                    if !issuer(subject_issuer) || audience != "api://AzureADTokenExchange" {
                        return Err(invalid("Entra federated assertion requires exact issuer and AzureADTokenExchange audience"));
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
    Ok(())
}
pub(super) fn validate_model_endpoint(
    config: &NativeAuthConfig,
    protocol: NativeProtocol,
    url: &Url,
) -> Result<(), ModelError> {
    match config {
        NativeAuthConfig::AwsAssumeRole { region, .. }
        | NativeAuthConfig::AwsSso { region, .. } => {
            let host = url.host_str().unwrap_or_default();
            if protocol != NativeProtocol::Bedrock
                || !loopback(url)
                    && (url.port().is_some()
                        || host != format!("bedrock-runtime.{region}.amazonaws.com")
                            && host != format!("bedrock-runtime.{region}.amazonaws.com.cn"))
            {
                return Err(invalid("derived AWS credentials require the exact configured Bedrock regional endpoint"));
            }
        }
        NativeAuthConfig::GoogleExternalAccount { .. } => {
            let approved = url.host_str().is_some_and(|host| {
                host == "aiplatform.googleapis.com"
                    || host
                        .strip_suffix("-aiplatform.googleapis.com")
                        .is_some_and(region_valid)
            });
            if protocol != NativeProtocol::Vertex
                || !loopback(url) && (!approved || url.port().is_some())
            {
                return Err(invalid(
                    "workload identity requires an approved Vertex endpoint",
                ));
            }
        }
        NativeAuthConfig::AzureEntra { resource_host, .. } => {
            if protocol != NativeProtocol::Azure
                || !loopback(url)
                    && (url.host_str() != Some(resource_host.as_str()) || url.port().is_some())
            {
                return Err(invalid(
                    "Entra token requires the exact configured Azure OpenAI resource",
                ));
            }
        }
        _ => return Err(invalid("unsupported expanded cloud credential source")),
    }
    Ok(())
}
fn env_secret(variable: &str) -> Result<String, ModelError> {
    std::env::var(variable)
        .ok()
        .filter(|v| valid_secret(v))
        .ok_or_else(|| {
            invalid("explicit cloud credential environment value is unavailable or invalid")
        })
}
fn subject_token(source: &SubjectTokenSource) -> Result<String, ModelError> {
    let value = match source {
        SubjectTokenSource::Environment { variable } => env_secret(variable)?,
        SubjectTokenSource::File { path, format } => {
            let bytes = bounded_file(path)?;
            match format {
                TokenFileFormat::Text => std::str::from_utf8(&bytes)
                    .map_err(|_| invalid("subject token is not UTF-8"))?
                    .trim()
                    .to_owned(),
                TokenFileFormat::Json { field } => serde_json::from_slice::<Value>(&bytes)
                    .ok()
                    .and_then(|v| v.get(field).and_then(Value::as_str).map(str::to_owned))
                    .ok_or_else(|| invalid("subject token JSON lacks the explicit field"))?,
            }
        }
    };
    if !valid_secret(&value) {
        return Err(invalid(
            "subject token is empty, too large or contains controls",
        ));
    }
    Ok(value)
}
fn subject_claims(token: &str, expected_issuer: &str, audience: &str) -> Result<(), ModelError> {
    let parts = token.split('.').collect::<Vec<_>>();
    if parts.len() != 3 || parts[2].is_empty() {
        return Err(invalid("federated subject must be a signed JWT"));
    }
    let decode = |value: &str| {
        URL_SAFE_NO_PAD
            .decode(value)
            .ok()
            .and_then(|v| serde_json::from_slice::<Value>(&v).ok())
    };
    let header = decode(parts[0]).ok_or_else(|| invalid("invalid federated JWT header"))?;
    if !matches!(
        header.get("alg").and_then(Value::as_str),
        Some("RS256" | "ES256" | "RS384" | "RS512" | "ES384" | "PS256" | "EdDSA")
    ) {
        return Err(invalid(
            "federated JWT must declare a supported signature algorithm",
        ));
    }
    let claims = decode(parts[1]).ok_or_else(|| invalid("invalid federated JWT claims"))?;
    let aud = claims.get("aud").is_some_and(|v| {
        v.as_str() == Some(audience)
            || v.as_array()
                .is_some_and(|a| a.iter().any(|s| s.as_str() == Some(audience)))
    });
    if claims.get("iss").and_then(Value::as_str) != Some(expected_issuer)
        || !aud
        || claims
            .get("exp")
            .and_then(Value::as_i64)
            .is_none_or(|t| t <= OffsetDateTime::now_utc().unix_timestamp() + 60)
        || claims
            .get("nbf")
            .and_then(Value::as_i64)
            .is_some_and(|t| t > OffsetDateTime::now_utc().unix_timestamp() + 30)
    {
        return Err(invalid(
            "federated subject issuer, audience or validity differs from the frozen binding",
        ));
    }
    // The identity service verifies the signature against its registered
    // issuer. These local checks are pre-dispatch routing checks, not a claim
    // that an unverified JWT has been authenticated by this host.
    Ok(())
}
fn fingerprint(parts: &[&[u8]]) -> [u8; 32] {
    let mut hash = Sha256::new();
    for value in parts {
        hash.update((value.len() as u64).to_be_bytes());
        hash.update(value);
    }
    hash.finalize().into()
}
fn form_bytes(fields: &[(&str, String)]) -> Vec<u8> {
    let mut url = Url::parse("http://localhost/").expect("static URL");
    {
        let mut pairs = url.query_pairs_mut();
        for (name, value) in fields {
            pairs.append_pair(name, value);
        }
    }
    url.query().unwrap_or("").as_bytes().to_vec()
}
async fn bounded_response(response: reqwest::Response) -> Result<Vec<u8>, ModelError> {
    let mut response = response;
    let status = response.status();
    let mut bytes = Vec::new();
    while let Some(part) = response.chunk().await.map_err(|_| ModelError::Auth {
        detail: "identity service response interrupted".into(),
    })? {
        if bytes.len().saturating_add(part.len()) > MAX_FILE as usize {
            return Err(invalid("identity service response exceeds 256 KiB"));
        }
        bytes.extend_from_slice(&part);
    }
    if !status.is_success() {
        return Err(ModelError::Auth {
            detail: format!("identity service HTTP {}", status.as_u16()),
        });
    }
    Ok(bytes)
}
async fn json_response(request: reqwest::RequestBuilder) -> Result<Value, ModelError> {
    let response = request.send().await.map_err(|_| ModelError::Auth {
        detail: "identity service transport failed".into(),
    })?;
    serde_json::from_slice(&bounded_response(response).await?)
        .map_err(|_| invalid("identity service returned invalid JSON"))
}
fn expiry(value: &str) -> Result<i64, ModelError> {
    let value = value
        .strip_suffix("UTC")
        .map(|v| format!("{v}Z"))
        .unwrap_or_else(|| value.to_owned());
    OffsetDateTime::parse(&value, &Rfc3339)
        .map(|v| v.unix_timestamp())
        .map_err(|_| invalid("identity service returned invalid expiration"))
}
fn future_expiry(value: i64) -> Result<i64, ModelError> {
    let now = OffsetDateTime::now_utc().unix_timestamp();
    if value <= now + 60 || value > now + 86400 {
        return Err(invalid(
            "identity service credentials have invalid or near expiration",
        ));
    }
    Ok(value)
}
fn token_response(value: &Value) -> Result<(String, i64), ModelError> {
    let token = value
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|v| valid_secret(v))
        .ok_or_else(|| invalid("identity service returned no valid access token"))?;
    if !value
        .get("token_type")
        .and_then(Value::as_str)
        .is_some_and(|v| v.eq_ignore_ascii_case("Bearer"))
    {
        return Err(invalid("identity service token type is not Bearer"));
    }
    let ttl = value
        .get("expires_in")
        .and_then(Value::as_u64)
        .filter(|v| *v > 60 && *v <= 86400)
        .ok_or_else(|| invalid("identity service token expiration is invalid"))?;
    Ok((
        token.to_owned(),
        OffsetDateTime::now_utc().unix_timestamp() + ttl as i64,
    ))
}
impl NativeAuth {
    pub(super) async fn expanded_headers(
        &self,
        _protocol: NativeProtocol,
        url: &Url,
        body: &[u8],
    ) -> Result<HeaderMap, ModelError> {
        let mut cache = self.expanded_cache.lock().await;
        match &self.config {
            NativeAuthConfig::AwsAssumeRole {
                region,
                role_arn,
                session_name,
                source,
                external_id_env,
                sts_endpoint,
            } => {
                let (source, source_bytes) = match source {
                    AwsSource::Environment => {
                        let keys = aws_environment()?;
                        let bytes = serde_json::to_vec(&(&keys.access, &keys.secret, &keys.token))
                            .map_err(|_| invalid("cannot identify AWS source"))?;
                        (keys, bytes)
                    }
                    AwsSource::SharedFile { path, profile } => {
                        let bytes = bounded_file(path)?;
                        (aws_shared(&bytes, profile)?, bytes)
                    }
                };
                let external = external_id_env.as_deref().map(env_secret).transpose()?;
                let fp =
                    fingerprint(&[&source_bytes, external.as_deref().unwrap_or("").as_bytes()]);
                if cache.aws.as_ref().is_none_or(|v| {
                    v.fingerprint != fp
                        || v.expires <= OffsetDateTime::now_utc().unix_timestamp() + 60
                }) {
                    cache.aws = None;
                    let (keys, expires) = self
                        .assume_role(
                            region,
                            role_arn,
                            session_name,
                            &source,
                            external.as_deref(),
                            sts_endpoint.as_deref(),
                        )
                        .await?;
                    cache.aws = Some(CachedAws {
                        fingerprint: fp,
                        keys,
                        expires,
                    });
                }
                sigv4(
                    &cache.aws.as_ref().unwrap().keys,
                    region,
                    url,
                    body,
                    OffsetDateTime::now_utc(),
                )
            }
            NativeAuthConfig::AwsSso {
                region,
                sso_region,
                account_id,
                role_name,
                start_url,
                token_file,
                portal_endpoint,
                oidc_endpoint,
            } => {
                let bytes = bounded_file(token_file)?;
                let fp = fingerprint(&[&bytes]);
                if cache.aws.as_ref().is_none_or(|v| {
                    v.fingerprint != fp
                        || v.expires <= OffsetDateTime::now_utc().unix_timestamp() + 60
                }) {
                    cache.aws = None;
                    let value: Value = serde_json::from_slice(&bytes)
                        .map_err(|_| invalid("invalid SSO token cache JSON"))?;
                    if value.get("startUrl").and_then(Value::as_str) != Some(start_url)
                        || value.get("region").and_then(Value::as_str) != Some(sso_region)
                    {
                        return Err(invalid(
                            "SSO token cache differs from the explicit start URL or region",
                        ));
                    }
                    self.sso_access(&value, fp, sso_region, oidc_endpoint.as_deref(), &mut cache)
                        .await?;
                    let access = cache.sso.as_ref().unwrap().access.clone();
                    let mut endpoint = endpoint(
                        portal_endpoint.as_deref(),
                        &format!(
                            "https://portal.sso.{sso_region}.amazonaws.com/federation/credentials"
                        ),
                    )?;
                    endpoint
                        .query_pairs_mut()
                        .append_pair("account_id", account_id)
                        .append_pair("role_name", role_name);
                    let value = json_response(
                        self.client
                            .get(endpoint)
                            .header("x-amz-sso_bearer_token", header(&access)?),
                    )
                    .await?;
                    let value = value
                        .get("roleCredentials")
                        .ok_or_else(|| invalid("SSO response lacks role credentials"))?;
                    let field = |key: &str| {
                        value
                            .get(key)
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .ok_or_else(|| {
                                invalid("SSO response lacks required role credential field")
                            })
                    };
                    let keys = validate_aws(AwsKeys {
                        access: field("accessKeyId")?,
                        secret: field("secretAccessKey")?,
                        token: Some(field("sessionToken")?),
                    })?;
                    let expires = future_expiry(
                        value
                            .get("expiration")
                            .and_then(Value::as_i64)
                            .ok_or_else(|| invalid("SSO credentials lack expiration"))?
                            / 1000,
                    )?;
                    cache.aws = Some(CachedAws {
                        fingerprint: fp,
                        keys,
                        expires,
                    });
                }
                sigv4(
                    &cache.aws.as_ref().unwrap().keys,
                    region,
                    url,
                    body,
                    OffsetDateTime::now_utc(),
                )
            }
            NativeAuthConfig::GoogleExternalAccount {
                audience,
                subject_issuer,
                subject_audience,
                subject_token_source,
                token_endpoint,
                impersonation,
            } => {
                let subject = subject_token(subject_token_source)?;
                subject_claims(&subject, subject_issuer, subject_audience)?;
                let fp = fingerprint(&[subject.as_bytes()]);
                if cache.oauth.as_ref().is_none_or(|v| {
                    v.fingerprint != fp
                        || v.expires <= OffsetDateTime::now_utc().unix_timestamp() + 60
                }) {
                    cache.oauth = None;
                    let uri = endpoint(
                        token_endpoint.as_deref(),
                        "https://sts.googleapis.com/v1/token",
                    )?;
                    let value = json_response(self.client.post(uri).form(&[
                        (
                            "grant_type",
                            "urn:ietf:params:oauth:grant-type:token-exchange",
                        ),
                        ("audience", audience.as_str()),
                        ("scope", "https://www.googleapis.com/auth/cloud-platform"),
                        (
                            "requested_token_type",
                            "urn:ietf:params:oauth:token-type:access_token",
                        ),
                        ("subject_token_type", "urn:ietf:params:oauth:token-type:jwt"),
                        ("subject_token", subject.as_str()),
                    ]))
                    .await?;
                    if value.get("issued_token_type").is_some_and(|v| {
                        v.as_str() != Some("urn:ietf:params:oauth:token-type:access_token")
                    }) {
                        return Err(invalid(
                            "workload exchange returned an unexpected issued token type",
                        ));
                    }
                    let (mut token, mut expires) = token_response(&value)?;
                    if let Some(config) = impersonation {
                        let uri=endpoint(config.endpoint.as_deref(),&format!("https://iamcredentials.googleapis.com/v1/projects/-/serviceAccounts/{}:generateAccessToken",config.service_account))?;
                        let value=json_response(self.client.post(uri).headers(bearer_headers(&token)?).json(&json!({"scope":["https://www.googleapis.com/auth/cloud-platform"],"lifetime":"3600s"}))).await?;
                        token = value
                            .get("accessToken")
                            .and_then(Value::as_str)
                            .filter(|v| valid_secret(v))
                            .ok_or_else(|| {
                                invalid("impersonation response lacks valid access token")
                            })?
                            .to_owned();
                        expires =
                            future_expiry(expiry(
                                value.get("expireTime").and_then(Value::as_str).ok_or_else(
                                    || invalid("impersonation response lacks expiration"),
                                )?,
                            )?)?;
                    }
                    cache.oauth = Some(CachedToken {
                        fingerprint: fp,
                        token,
                        expires,
                    });
                }
                bearer_headers(&cache.oauth.as_ref().unwrap().token)
            }
            NativeAuthConfig::AzureEntra {
                tenant_id,
                client_id,
                credential,
                token_endpoint,
                ..
            } => {
                let (field, secret) = match credential {
                    EntraCredential::ClientSecretEnvironment { variable } => {
                        ("client_secret", env_secret(variable)?)
                    }
                    EntraCredential::FederatedAssertion {
                        source,
                        issuer,
                        audience,
                    } => {
                        let token = subject_token(source)?;
                        subject_claims(&token, issuer, audience)?;
                        ("client_assertion", token)
                    }
                };
                let fp = fingerprint(&[secret.as_bytes()]);
                if cache.oauth.as_ref().is_none_or(|v| {
                    v.fingerprint != fp
                        || v.expires <= OffsetDateTime::now_utc().unix_timestamp() + 60
                }) {
                    cache.oauth = None;
                    let mut fields = vec![
                        ("grant_type", "client_credentials"),
                        ("client_id", client_id.as_str()),
                        ("scope", "https://cognitiveservices.azure.com/.default"),
                        (field, secret.as_str()),
                    ];
                    if field == "client_assertion" {
                        fields.push((
                            "client_assertion_type",
                            "urn:ietf:params:oauth:client-assertion-type:jwt-bearer",
                        ));
                    }
                    let uri = endpoint(
                        token_endpoint.as_deref(),
                        &format!("https://login.microsoftonline.com/{tenant_id}/oauth2/v2.0/token"),
                    )?;
                    let value = json_response(self.client.post(uri).form(&fields)).await?;
                    let (token, expires) = token_response(&value)?;
                    cache.oauth = Some(CachedToken {
                        fingerprint: fp,
                        token,
                        expires,
                    });
                }
                bearer_headers(&cache.oauth.as_ref().unwrap().token)
            }
            _ => Err(invalid("unsupported explicit identity exchange")),
        }
    }
    async fn assume_role(
        &self,
        region: &str,
        role: &str,
        session: &str,
        source: &AwsKeys,
        external: Option<&str>,
        configured_endpoint: Option<&str>,
    ) -> Result<(AwsKeys, i64), ModelError> {
        let (partition, account, role_name) = role_parts(role)?;
        let suffix = if partition == "aws-cn" {
            "amazonaws.com.cn"
        } else {
            "amazonaws.com"
        };
        let uri = endpoint(
            configured_endpoint,
            &format!("https://sts.{region}.{suffix}/"),
        )?;
        let mut fields = vec![
            ("Action", "AssumeRole".to_owned()),
            ("Version", "2011-06-15".to_owned()),
            ("RoleArn", role.to_owned()),
            ("RoleSessionName", session.to_owned()),
            ("DurationSeconds", "3600".to_owned()),
        ];
        if let Some(value) = external {
            fields.push(("ExternalId", value.to_owned()));
        }
        let body = form_bytes(&fields);
        let headers = sigv4_service(
            source,
            region,
            "sts",
            "application/x-www-form-urlencoded",
            &uri,
            &body,
            OffsetDateTime::now_utc(),
        )?;
        let response = self
            .client
            .post(uri)
            .headers(headers)
            .body(body)
            .send()
            .await
            .map_err(|_| ModelError::Auth {
                detail: "STS transport failed".into(),
            })?;
        let bytes = bounded_response(response).await?;
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| invalid("STS returned invalid XML encoding"))?;
        if text.contains("<!") {
            return Err(invalid(
                "STS XML declarations and entities are not supported",
            ));
        }
        let credentials = xml_field(text, "Credentials")?;
        let keys = validate_aws(AwsKeys {
            access: xml_field(&credentials, "AccessKeyId")?,
            secret: xml_field(&credentials, "SecretAccessKey")?,
            token: Some(xml_field(&credentials, "SessionToken")?),
        })?;
        let expires = future_expiry(expiry(&xml_field(&credentials, "Expiration")?)?)?;
        let assumed = xml_field(text, "AssumedRoleUser")?;
        let expected = format!("arn:{partition}:sts::{account}:assumed-role/{role_name}/{session}");
        if xml_field(&assumed, "Arn")? != expected {
            return Err(invalid(
                "STS returned a different account, role or session identity",
            ));
        }
        Ok((keys, expires))
    }
    async fn sso_access(
        &self,
        value: &Value,
        fp: [u8; 32],
        region: &str,
        configured_endpoint: Option<&str>,
        cache: &mut ExpandedCache,
    ) -> Result<(), ModelError> {
        let now = OffsetDateTime::now_utc().unix_timestamp();
        if cache
            .sso
            .as_ref()
            .is_some_and(|v| v.fingerprint == fp && v.expires > now + 60)
        {
            return Ok(());
        }
        let previous = cache.sso.take().filter(|v| v.fingerprint == fp);
        let field = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .filter(|v| valid_secret(v))
                .ok_or_else(|| {
                    invalid("SSO cache lacks required token or client-registration field")
                })
        };
        let cached_expiry = expiry(field("expiresAt")?)?;
        if cached_expiry > now + 60 && previous.is_none() {
            cache.sso = Some(CachedSso {
                fingerprint: fp,
                access: field("accessToken")?.to_owned(),
                refresh: value
                    .get("refreshToken")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                expires: cached_expiry,
            });
            return Ok(());
        }
        let registration = expiry(field("registrationExpiresAt")?)?;
        if registration <= now + 60 {
            return Err(invalid(
                "SSO client registration is expired; explicit login is required",
            ));
        }
        let refresh = previous
            .and_then(|v| v.refresh)
            .or_else(|| {
                value
                    .get("refreshToken")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .filter(|v| valid_secret(v))
            .ok_or_else(|| {
                invalid("SSO refresh token is unavailable; explicit login is required")
            })?;
        let uri = endpoint(
            configured_endpoint,
            &format!("https://oidc.{region}.amazonaws.com/token"),
        )?;
        let response=json_response(self.client.post(uri).json(&json!({"grantType":"refresh_token","clientId":field("clientId")?,"clientSecret":field("clientSecret")?,"refreshToken":refresh}))).await?;
        if response
            .get("tokenType")
            .is_some_and(|v| !v.as_str().is_some_and(|v| v.eq_ignore_ascii_case("Bearer")))
        {
            return Err(invalid("SSO refresh returned an unsupported token type"));
        }
        let access = response
            .get("accessToken")
            .and_then(Value::as_str)
            .filter(|v| valid_secret(v))
            .ok_or_else(|| invalid("SSO refresh returned no access token"))?
            .to_owned();
        let ttl = response
            .get("expiresIn")
            .and_then(Value::as_i64)
            .filter(|v| *v > 60 && *v <= 86400)
            .ok_or_else(|| invalid("SSO refresh returned invalid expiry"))?;
        let refresh = response
            .get("refreshToken")
            .and_then(Value::as_str)
            .filter(|v| valid_secret(v))
            .map(str::to_owned)
            .unwrap_or(refresh);
        cache.sso = Some(CachedSso {
            fingerprint: fp,
            access,
            refresh: Some(refresh),
            expires: now + ttl,
        });
        Ok(())
    }
}
fn xml_field(text: &str, tag: &str) -> Result<String, ModelError> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    if text.matches(&open).count() != 1 || text.matches(&close).count() != 1 {
        return Err(invalid("STS XML field missing or duplicated"));
    }
    let value = text
        .split_once(&open)
        .and_then(|(_, v)| v.split_once(&close))
        .map(|(v, _)| v)
        .ok_or_else(|| invalid("STS XML field malformed"))?;
    if value.contains('&') {
        return Err(invalid("STS XML credential entity encoding is unsupported"));
    }
    Ok(value.to_owned())
}
