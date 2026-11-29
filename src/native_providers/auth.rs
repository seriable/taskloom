//! Explicit AWS signing and Vertex ADC. No metadata, commands or fallback chain.
use super::NativeProtocol;
use crate::gateway::ModelError;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use reqwest::{
    header::{HeaderMap, HeaderValue},
    Url,
};
use ring::{hmac, rand::SystemRandom, signature};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, io::Read, path::PathBuf, sync::Arc};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use tokio::sync::Mutex;
mod expanded;
pub use expanded::{
    AwsSource, EntraCredential, GoogleImpersonation, SubjectTokenSource, TokenFileFormat,
};

const MAX_FILE: u64 = 256 * 1024;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum NativeAuthConfig {
    AwsEnvironment {
        region: String,
    },
    AwsSharedFile {
        region: String,
        path: PathBuf,
        profile: String,
    },
    VertexAdc {
        path: PathBuf,
    },
    /// Reads only GOOGLE_APPLICATION_CREDENTIALS. No directory discovery.
    VertexAdcEnvironment,
    AwsAssumeRole {
        region: String,
        role_arn: String,
        session_name: String,
        source: AwsSource,
        #[serde(default)]
        external_id_env: Option<String>,
        #[serde(default)]
        sts_endpoint: Option<String>,
    },
    AwsSso {
        region: String,
        sso_region: String,
        account_id: String,
        role_name: String,
        start_url: String,
        token_file: PathBuf,
        #[serde(default)]
        portal_endpoint: Option<String>,
        #[serde(default)]
        oidc_endpoint: Option<String>,
    },
    GoogleExternalAccount {
        audience: String,
        subject_issuer: String,
        subject_audience: String,
        subject_token_source: SubjectTokenSource,
        #[serde(default)]
        token_endpoint: Option<String>,
        #[serde(default)]
        impersonation: Option<GoogleImpersonation>,
    },
    AzureEntra {
        tenant_id: String,
        client_id: String,
        resource_host: String,
        credential: EntraCredential,
        #[serde(default)]
        token_endpoint: Option<String>,
    },
}
#[derive(Clone)]
pub struct NativeAuth {
    config: NativeAuthConfig,
    client: reqwest::Client,
    cache: Arc<Mutex<Option<CachedToken>>>,
    expanded_cache: Arc<Mutex<expanded::ExpandedCache>>,
}
impl std::fmt::Debug for NativeAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeAuth")
            .field("identity", &self.identity())
            .finish_non_exhaustive()
    }
}
struct CachedToken {
    fingerprint: [u8; 32],
    token: String,
    expires: i64,
}
struct AwsKeys {
    access: String,
    secret: String,
    token: Option<String>,
}
fn invalid(message: &'static str) -> ModelError {
    ModelError::misconfigured(message)
}
fn valid_secret(value: &str) -> bool {
    !value.is_empty() && value.len() <= 32768 && !value.chars().any(char::is_control)
}
fn region_valid(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
fn header(value: &str) -> Result<HeaderValue, ModelError> {
    let mut value =
        HeaderValue::from_str(value).map_err(|_| invalid("invalid cloud authentication header"))?;
    value.set_sensitive(true);
    Ok(value)
}
fn bounded_file(path: &std::path::Path) -> Result<Vec<u8>, ModelError> {
    let file =
        std::fs::File::open(path).map_err(|_| invalid("cloud credential file is unavailable"))?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid("cloud credential file cannot be read"))?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(invalid("cloud credential file exceeds 256 KiB"));
    }
    Ok(bytes)
}
fn loopback(url: &Url) -> bool {
    url.host_str().is_some_and(|host| {
        host.eq_ignore_ascii_case("localhost")
            || host
                .trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    })
}
impl NativeAuthConfig {
    /// Pure validation. Does not read files/environment or contact services.
    pub fn validate(&self) -> Result<(), ModelError> {
        expanded::validate_config(self)?;
        match self {
            Self::AwsEnvironment { region } | Self::AwsSharedFile { region, .. }
                if !region_valid(region) =>
            {
                return Err(invalid("invalid explicit AWS region"))
            }
            Self::AwsSharedFile { path, profile, .. }
                if path.as_os_str().is_empty()
                    || profile.is_empty()
                    || profile.len() > 128
                    || profile.contains(['\r', '\n', '[', ']']) =>
            {
                return Err(invalid("invalid explicit AWS profile or credentials path"))
            }
            Self::VertexAdc { path } if path.as_os_str().is_empty() => {
                return Err(invalid("explicit ADC path is empty"))
            }
            _ => {}
        }
        Ok(())
    }
    pub fn build(&self) -> Result<NativeAuth, ModelError> {
        NativeAuth::from_config(self.clone())
    }
    pub fn resolve(&self) -> Result<NativeAuth, ModelError> {
        self.build()
    }
}
impl NativeAuth {
    pub fn from_config(config: NativeAuthConfig) -> Result<Self, ModelError> {
        config.validate()?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .retry(reqwest::retry::never())
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|_| invalid("cannot initialize credential refresh client"))?;
        Ok(Self {
            config,
            client,
            cache: Arc::new(Mutex::new(None)),
            expanded_cache: Arc::new(Mutex::new(expanded::ExpandedCache::default())),
        })
    }
    pub fn aws_environment(region: impl Into<String>) -> Result<Self, ModelError> {
        Self::from_config(NativeAuthConfig::AwsEnvironment {
            region: region.into(),
        })
    }
    pub fn aws_shared_file(
        region: impl Into<String>,
        path: impl Into<PathBuf>,
        profile: impl Into<String>,
    ) -> Result<Self, ModelError> {
        Self::from_config(NativeAuthConfig::AwsSharedFile {
            region: region.into(),
            path: path.into(),
            profile: profile.into(),
        })
    }
    pub fn vertex_adc(path: impl Into<PathBuf>) -> Result<Self, ModelError> {
        Self::from_config(NativeAuthConfig::VertexAdc { path: path.into() })
    }
    pub fn vertex_adc_from_env() -> Result<Self, ModelError> {
        Self::from_config(NativeAuthConfig::VertexAdcEnvironment)
    }
    /// Hash the explicit non-secret source selection, never a credential value.
    pub fn identity(&self) -> String {
        let bytes = serde_json::to_vec(&self.config).expect("source configuration serializes");
        format!("native-auth-v1:{}", hex::encode(Sha256::digest(bytes)))
    }
    pub fn config(&self) -> &NativeAuthConfig {
        &self.config
    }
    pub fn validate_protocol_endpoint(
        &self,
        protocol: NativeProtocol,
        url: &Url,
    ) -> Result<(), ModelError> {
        let mut checked = url.clone();
        if protocol == NativeProtocol::Vertex
            && url.query() == Some("alt=sse")
            && url.path().ends_with(":streamGenerateContent")
        {
            checked.set_query(None);
        }
        super::NativeProvider::validate_endpoint(protocol, checked.as_str())?;
        match &self.config {
            NativeAuthConfig::AwsEnvironment { region }
            | NativeAuthConfig::AwsSharedFile { region, .. } => {
                let host = url.host_str().unwrap_or_default();
                if protocol != NativeProtocol::Bedrock
                    || !loopback(url)
                        && (url.port().is_some()
                            || host != format!("bedrock-runtime.{region}.amazonaws.com")
                                && host != format!("bedrock-runtime.{region}.amazonaws.com.cn"))
                {
                    return Err(invalid("AWS credentials require Bedrock and the exact configured regional endpoint"));
                }
            }
            NativeAuthConfig::VertexAdc { .. } | NativeAuthConfig::VertexAdcEnvironment => {
                let approved = url.host_str().is_some_and(|host| {
                    host == "aiplatform.googleapis.com"
                        || host
                            .strip_suffix("-aiplatform.googleapis.com")
                            .is_some_and(region_valid)
                });
                if protocol != NativeProtocol::Vertex
                    || !loopback(url) && (!approved || url.port().is_some())
                {
                    return Err(invalid("ADC credentials require Vertex and an approved Google AI Platform endpoint"));
                }
            }
            _ => expanded::validate_model_endpoint(&self.config, protocol, url)?,
        }
        Ok(())
    }
    pub async fn headers(
        &self,
        protocol: NativeProtocol,
        url: &Url,
        body: &[u8],
    ) -> Result<HeaderMap, ModelError> {
        self.validate_protocol_endpoint(protocol, url)?;
        match &self.config {
            NativeAuthConfig::AwsEnvironment { region } => sigv4(
                &aws_environment()?,
                region,
                url,
                body,
                OffsetDateTime::now_utc(),
            ),
            NativeAuthConfig::AwsSharedFile {
                region,
                path,
                profile,
            } => sigv4(
                &aws_shared(&bounded_file(path)?, profile)?,
                region,
                url,
                body,
                OffsetDateTime::now_utc(),
            ),
            NativeAuthConfig::VertexAdc { path } => self.vertex_headers(bounded_file(path)?).await,
            NativeAuthConfig::VertexAdcEnvironment => {
                let path = std::env::var_os("GOOGLE_APPLICATION_CREDENTIALS")
                    .filter(|p| !p.is_empty())
                    .ok_or_else(|| invalid("GOOGLE_APPLICATION_CREDENTIALS is not configured"))?;
                self.vertex_headers(bounded_file(std::path::Path::new(&path))?)
                    .await
            }
            _ => self.expanded_headers(protocol, url, body).await,
        }
    }
    async fn vertex_headers(&self, bytes: Vec<u8>) -> Result<HeaderMap, ModelError> {
        let fingerprint: [u8; 32] = Sha256::digest(&bytes).into();
        let now = OffsetDateTime::now_utc().unix_timestamp();
        let mut cache = self.cache.lock().await;
        if let Some(cached) = cache
            .as_ref()
            .filter(|v| v.fingerprint == fingerprint && v.expires > now + 60)
        {
            return bearer_headers(&cached.token);
        }
        // Never use expired or rotated material if the refresh fails.
        *cache = None;
        let adc: Value =
            serde_json::from_slice(&bytes).map_err(|_| invalid("invalid ADC credential JSON"))?;
        let field = |name: &str| {
            adc.get(name)
                .and_then(Value::as_str)
                .filter(|s| valid_secret(s))
                .ok_or_else(|| invalid("ADC is missing a required credential field"))
        };
        let uri = adc
            .get("token_uri")
            .and_then(Value::as_str)
            .unwrap_or("https://oauth2.googleapis.com/token");
        validate_token_uri(uri)?;
        let form=match adc.get("type").and_then(Value::as_str) {
            Some("authorized_user")=>vec![("grant_type","refresh_token".to_owned()),("client_id",field("client_id")?.to_owned()),("client_secret",field("client_secret")?.to_owned()),("refresh_token",field("refresh_token")?.to_owned())],
            Some("service_account")=>{
                let key=adc.get("private_key").and_then(Value::as_str).filter(|s|s.len()<=32768).ok_or_else(||invalid("ADC service account requires a private key"))?;
                let assertion=service_assertion(field("client_email")?,key,uri,now)?;
                vec![("grant_type","urn:ietf:params:oauth:grant-type:jwt-bearer".to_owned()),("assertion",assertion)]
            }
            _=>return Err(invalid("ADC supports authorized_user or service_account only; external-account impersonation and metadata discovery are not enabled")),
        };
        let mut response = self
            .client
            .post(uri)
            .form(&form)
            .send()
            .await
            .map_err(|_| ModelError::Auth {
                detail: "ADC token refresh transport failed".into(),
            })?;
        let status = response.status();
        let mut result = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| ModelError::Auth {
            detail: "ADC token refresh response interrupted".into(),
        })? {
            if result.len().saturating_add(chunk.len()) > 64 * 1024 {
                return Err(invalid("ADC token response exceeds 64 KiB"));
            }
            result.extend_from_slice(&chunk);
        }
        if !status.is_success() {
            return Err(ModelError::Auth {
                detail: format!("ADC token refresh HTTP {}", status.as_u16()),
            });
        }
        let value: Value =
            serde_json::from_slice(&result).map_err(|_| invalid("invalid ADC token response"))?;
        let token = value
            .get("access_token")
            .and_then(Value::as_str)
            .filter(|s| valid_secret(s))
            .ok_or_else(|| invalid("ADC token response has no valid access token"))?;
        if !value
            .get("token_type")
            .and_then(Value::as_str)
            .is_some_and(|s| s.eq_ignore_ascii_case("bearer"))
        {
            return Err(invalid("ADC token response must declare Bearer token type"));
        }
        let ttl = value
            .get("expires_in")
            .and_then(Value::as_u64)
            .filter(|v| *v > 60 && *v <= 86400)
            .ok_or_else(|| {
                invalid("ADC token response must include an expiry between 61 and 86400 seconds")
            })?;
        let result = bearer_headers(token)?;
        *cache = Some(CachedToken {
            fingerprint,
            token: token.to_owned(),
            expires: OffsetDateTime::now_utc().unix_timestamp() + ttl as i64,
        });
        Ok(result)
    }
}
fn bearer_headers(token: &str) -> Result<HeaderMap, ModelError> {
    let mut headers = HeaderMap::new();
    headers.insert("authorization", header(&format!("Bearer {token}"))?);
    Ok(headers)
}
fn validate_token_uri(uri: &str) -> Result<(), ModelError> {
    let url = Url::parse(uri).map_err(|_| invalid("invalid ADC token endpoint"))?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.query().is_some()
        || !((url.scheme() == "https"
            && url.host_str() == Some("oauth2.googleapis.com")
            && url.path() == "/token"
            && url.port().is_none())
            || (loopback(&url) && matches!(url.scheme(), "http" | "https")))
    {
        return Err(invalid(
            "ADC token endpoint must be Google OAuth or an explicit loopback fixture",
        ));
    }
    Ok(())
}
fn aws_environment() -> Result<AwsKeys, ModelError> {
    let access = std::env::var("AWS_ACCESS_KEY_ID")
        .map_err(|_| invalid("AWS_ACCESS_KEY_ID is unavailable"))?;
    let secret = std::env::var("AWS_SECRET_ACCESS_KEY")
        .map_err(|_| invalid("AWS_SECRET_ACCESS_KEY is unavailable"))?;
    let token = match std::env::var("AWS_SESSION_TOKEN") {
        Ok(v) => Some(v),
        Err(std::env::VarError::NotPresent) => None,
        Err(_) => return Err(invalid("invalid AWS session token environment value")),
    };
    validate_aws(AwsKeys {
        access,
        secret,
        token,
    })
}
fn validate_aws(keys: AwsKeys) -> Result<AwsKeys, ModelError> {
    if !valid_secret(&keys.access)
        || !valid_secret(&keys.secret)
        || keys.access.contains(['/', ' ', ','])
        || keys.token.as_ref().is_some_and(|v| !valid_secret(v))
    {
        return Err(invalid("AWS credentials are incomplete or invalid"));
    }
    Ok(keys)
}
fn aws_shared(bytes: &[u8], profile: &str) -> Result<AwsKeys, ModelError> {
    let text =
        std::str::from_utf8(bytes).map_err(|_| invalid("AWS shared credentials must be UTF-8"))?;
    let mut active = false;
    let mut seen = false;
    let mut fields = BTreeMap::new();
    for line in text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with(['#', ';']))
    {
        if line.starts_with('[') && line.ends_with(']') {
            active = &line[1..line.len() - 1] == profile;
            if active {
                if seen {
                    return Err(invalid("duplicate AWS shared profile"));
                }
                seen = true;
            }
        } else if active {
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| invalid("invalid AWS shared credentials entry"))?;
            if fields
                .insert(key.trim().to_ascii_lowercase(), value.trim().to_owned())
                .is_some()
            {
                return Err(invalid("duplicate AWS shared credentials field"));
            }
        }
    }
    if fields.keys().any(|key| {
        !matches!(
            key.as_str(),
            "aws_access_key_id" | "aws_secret_access_key" | "aws_session_token" | "expiration"
        )
    }) {
        return Err(invalid("AWS shared profile supports only static/session keys; role, process, SSO and other credential sources are not enabled"));
    }
    if let Some(expiry) = fields.get("expiration") {
        let expiry = OffsetDateTime::parse(expiry, &Rfc3339)
            .map_err(|_| invalid("invalid AWS shared credentials expiration"))?;
        if expiry.unix_timestamp() <= OffsetDateTime::now_utc().unix_timestamp() + 60 {
            return Err(invalid(
                "AWS shared session credentials are expired or near expiry",
            ));
        }
    }
    validate_aws(AwsKeys {
        access: fields
            .remove("aws_access_key_id")
            .ok_or_else(|| invalid("selected AWS shared profile lacks access key"))?,
        secret: fields
            .remove("aws_secret_access_key")
            .ok_or_else(|| invalid("selected AWS shared profile lacks secret key"))?,
        token: fields.remove("aws_session_token"),
    })
}
fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
fn mac(key: &[u8], bytes: &[u8]) -> Vec<u8> {
    hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), bytes)
        .as_ref()
        .to_vec()
}
fn aws_encode(bytes: &[u8], slash: bool) -> String {
    let mut output = String::new();
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) || slash && byte == b'/' {
            output.push(byte as char);
        } else {
            use std::fmt::Write;
            write!(&mut output, "%{byte:02X}").expect("string write");
        }
    }
    output
}
fn sigv4(
    keys: &AwsKeys,
    region: &str,
    url: &Url,
    body: &[u8],
    now: OffsetDateTime,
) -> Result<HeaderMap, ModelError> {
    sigv4_service(keys, region, "bedrock", "application/json", url, body, now)
}
fn sigv4_service(
    keys: &AwsKeys,
    region: &str,
    service: &str,
    content_type: &str,
    url: &Url,
    body: &[u8],
    now: OffsetDateTime,
) -> Result<HeaderMap, ModelError> {
    let stamp = format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}Z",
        now.year(),
        u8::from(now.month()),
        now.day(),
        now.hour(),
        now.minute(),
        now.second()
    );
    let day = &stamp[..8];
    // Bedrock uses SigV4's default double URI encoding (including ARN segments).
    let path = aws_encode(url.path().as_bytes(), true);
    let mut query = url
        .query_pairs()
        .map(|(k, v)| {
            (
                aws_encode(k.as_bytes(), false),
                aws_encode(v.as_bytes(), false),
            )
        })
        .collect::<Vec<_>>();
    query.sort();
    let query = query
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");
    let host = url
        .host_str()
        .ok_or_else(|| invalid("AWS signing endpoint has no host"))?;
    let host = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    };
    let digest = sha(body);
    let mut values = BTreeMap::from([
        ("content-type", content_type.to_owned()),
        ("host", host),
        ("x-amz-content-sha256", digest.clone()),
        ("x-amz-date", stamp.clone()),
    ]);
    if let Some(token) = &keys.token {
        values.insert("x-amz-security-token", token.clone());
    }
    let signed = values.keys().copied().collect::<Vec<_>>().join(";");
    let canonical_headers = values
        .iter()
        .map(|(k, v)| {
            format!(
                "{k}:{}\n",
                v.split_whitespace().collect::<Vec<_>>().join(" ")
            )
        })
        .collect::<String>();
    let canonical = format!("POST\n{path}\n{query}\n{canonical_headers}\n{signed}\n{digest}");
    let scope = format!("{day}/{region}/{service}/aws4_request");
    let string = format!(
        "AWS4-HMAC-SHA256\n{stamp}\n{scope}\n{}",
        sha(canonical.as_bytes())
    );
    let key = mac(format!("AWS4{}", keys.secret).as_bytes(), day.as_bytes());
    let key = mac(&key, region.as_bytes());
    let key = mac(&key, service.as_bytes());
    let key = mac(&key, b"aws4_request");
    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed}, Signature={}",
        keys.access,
        hex::encode(mac(&key, string.as_bytes()))
    );
    let mut headers = HeaderMap::new();
    for (k, v) in values {
        headers.insert(reqwest::header::HeaderName::from_static(k), header(&v)?);
    }
    headers.insert("authorization", header(&authorization)?);
    Ok(headers)
}
fn service_assertion(
    issuer: &str,
    pem: &str,
    audience: &str,
    now: i64,
) -> Result<String, ModelError> {
    let (start, end, pkcs8) = if pem.starts_with("-----BEGIN PRIVATE KEY-----") {
        (
            "-----BEGIN PRIVATE KEY-----",
            "-----END PRIVATE KEY-----",
            true,
        )
    } else if pem.starts_with("-----BEGIN RSA PRIVATE KEY-----") {
        (
            "-----BEGIN RSA PRIVATE KEY-----",
            "-----END RSA PRIVATE KEY-----",
            false,
        )
    } else {
        return Err(invalid("ADC RSA key must be PKCS8 or PKCS1 PEM"));
    };
    let data = pem
        .trim()
        .strip_prefix(start)
        .and_then(|v| v.strip_suffix(end))
        .ok_or_else(|| invalid("invalid ADC RSA PEM key"))?;
    let data = data
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>();
    let der = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| invalid("invalid ADC RSA PEM encoding"))?;
    let key = if pkcs8 {
        signature::RsaKeyPair::from_pkcs8(&der)
    } else {
        signature::RsaKeyPair::from_der(&der)
    }
    .map_err(|_| invalid("invalid ADC RSA signing key"))?;
    let claims = json!({"iss":issuer,"scope":"https://www.googleapis.com/auth/cloud-platform","aud":audience,"iat":now,"exp":now+3600});
    let input = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256","typ":"JWT"}"#),
        URL_SAFE_NO_PAD.encode(
            serde_json::to_vec(&claims).map_err(|_| invalid("cannot encode ADC assertion"))?
        )
    );
    let mut signed = vec![0; key.public().modulus_len()];
    key.sign(
        &signature::RSA_PKCS1_SHA256,
        &SystemRandom::new(),
        input.as_bytes(),
        &mut signed,
    )
    .map_err(|_| invalid("ADC JWT signing failed"))?;
    Ok(format!("{input}.{}", URL_SAFE_NO_PAD.encode(signed)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signature_matches_independent_botocore_vector_with_encoded_model_path() {
        let url=Url::parse("https://bedrock-runtime.us-east-1.amazonaws.com/model/arn%3Aaws%3Abedrock%3Aus-east-1%3A123456789012%3Ainference-profile%2Fdemo/converse").unwrap();
        let keys = AwsKeys {
            access: "AKIDEXAMPLE".into(),
            secret: "example-secret".into(),
            token: Some("example-session".into()),
        };
        let now = OffsetDateTime::parse("2026-11-29T01:02:03Z", &Rfc3339).unwrap();
        let headers = sigv4(&keys, "us-east-1", &url, br#"{"hello":"world"}"#, now).unwrap();
        assert_eq!(headers["authorization"],"AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20261129/us-east-1/bedrock/aws4_request, SignedHeaders=content-type;host;x-amz-content-sha256;x-amz-date;x-amz-security-token, Signature=8f382bbb18dd910889cc9696c21b48462fa678e8259d97b85203eb6a7088f633");
        assert!(headers["authorization"].is_sensitive());
        assert!(headers["x-amz-security-token"].is_sensitive());
        assert_ne!(
            headers["authorization"],
            sigv4(&keys, "us-east-1", &url, b"different-body", now).unwrap()["authorization"]
        );
    }
    #[test]
    fn shared_profiles_fail_closed_on_duplicates_roles_and_expiry() {
        let normal=b"[other]\naws_access_key_id=OTHER\n[selected]\naws_access_key_id=AKID\naws_secret_access_key=SECRET\naws_session_token=TOKEN\n";
        let keys = aws_shared(normal, "selected").unwrap();
        assert_eq!(keys.access, "AKID");
        assert_eq!(keys.token.as_deref(), Some("TOKEN"));
        assert!(aws_shared(normal, "missing").is_err());
        for extra in [
            "credential_process=cat secrets",
            "role_arn=arn:example",
            "sso_session=unattended",
            "aws_access_key_id=DUP",
            "expiration=2000-01-01T00:00:00Z",
            "[selected]\naws_access_key_id=DUP",
        ] {
            assert!(
                aws_shared(
                    format!("{}{extra}\n", std::str::from_utf8(normal).unwrap()).as_bytes(),
                    "selected"
                )
                .is_err(),
                "accepted {extra}"
            );
        }
    }
    #[test]
    fn service_account_assertion_is_verifiable_rs256_with_bounded_claims() {
        // Deliberately public fixture key; never used by a cloud account.
        let fixture: Value =
            serde_json::from_str(include_str!("../../tests/data/native-adc-test-rsa.json"))
                .unwrap();
        let assertion = service_assertion(
            "fixture@example.invalid",
            fixture["private_key_pem"].as_str().unwrap(),
            "https://oauth2.googleapis.com/token",
            1234,
        )
        .unwrap();
        let (input, signed) = assertion.rsplit_once('.').unwrap();
        signature::UnparsedPublicKey::new(
            &signature::RSA_PKCS1_2048_8192_SHA256,
            base64::engine::general_purpose::STANDARD
                .decode(fixture["public_key_der_base64"].as_str().unwrap())
                .unwrap(),
        )
        .verify(input.as_bytes(), &URL_SAFE_NO_PAD.decode(signed).unwrap())
        .unwrap();
        let claims: Value = serde_json::from_slice(
            &URL_SAFE_NO_PAD
                .decode(input.split('.').nth(1).unwrap())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(claims["iat"], 1234);
        assert_eq!(claims["exp"], 4834);
        assert_eq!(claims["aud"], "https://oauth2.googleapis.com/token");
        assert_eq!(
            claims["scope"],
            "https://www.googleapis.com/auth/cloud-platform"
        );
    }
    #[test]
    fn token_destinations_reject_remote_custom_hosts_and_url_credentials() {
        for uri in [
            "https://evil.invalid/token",
            "http://oauth2.googleapis.com/token",
            "https://oauth2.googleapis.com/other",
            "https://oauth2.googleapis.com/token?key=secret",
            "http://user:pass@127.0.0.1/token",
            "http://169.254.169.254/token",
        ] {
            assert!(validate_token_uri(uri).is_err());
        }
        assert!(validate_token_uri("https://oauth2.googleapis.com/token").is_ok());
        assert!(validate_token_uri("http://127.0.0.1:1234/token").is_ok());
    }
    #[tokio::test]
    async fn near_expiry_cached_token_is_refreshed_instead_of_reused() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let uri = format!("http://{}/token", listener.local_addr().unwrap());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("adc.json");
        let bytes=serde_json::to_vec(&json!({"type":"authorized_user","client_id":"fixture","client_secret":"fixture-secret","refresh_token":"fixture-refresh","token_uri":uri})).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        let auth = NativeAuth::vertex_adc(path).unwrap();
        *auth.cache.lock().await = Some(CachedToken {
            fingerprint: Sha256::digest(&bytes).into(),
            token: "old-near-expiry".into(),
            expires: OffsetDateTime::now_utc().unix_timestamp() + 30,
        });
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buffer = [0; 4096];
            let _ = socket.read(&mut buffer).await.unwrap();
            let body =
                json!({"access_token":"refreshed-token","token_type":"Bearer","expires_in":3600})
                    .to_string();
            socket
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        });
        let headers=auth.headers(NativeProtocol::Vertex,&Url::parse("https://us-central1-aiplatform.googleapis.com/v1/projects/p/locations/us-central1/publishers/google/models/m:generateContent").unwrap(),b"{}").await.unwrap();
        assert_eq!(headers["authorization"], "Bearer refreshed-token");
        server.await.unwrap();
    }
}
