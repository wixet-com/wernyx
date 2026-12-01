//! Verificador JWT con claves públicas de un JWKS (feature `auth-jwt`).
//!
//! Un único algoritmo, fijado por configuración ([`JwtAlgorithm`]): nunca se lee del token
//! ni se prueban alternativas. `none` y los algoritmos simétricos (HS*) no existen aquí.
//! Presets: [`JwtConfig::better_auth`] (EdDSA) y [`JwtConfig::cognito`] (RS256). Ver
//! [`guides::authentication`](crate::guides::authentication).

use std::{
    collections::HashMap,
    net::IpAddr,
    str::FromStr,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crate::error::{ConfigError, ensure_config};
use axum::http::request::Parts;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use jsonwebtoken::{
    Algorithm, DecodingKey, Header, Validation, decode, decode_header,
    jwk::{AlgorithmParameters, EllipticCurve, Jwk},
};
use serde_json::{Map, Value};
use tokio::sync::Mutex;

use super::super::{AuthIdentity, AuthProfile, AuthenticationProvider, bearer_token};
use crate::http::ApiError;

const MAX_JWKS_BYTES: usize = 256 * 1024;
const MAX_JWKS_KEYS: usize = 64;
const MAX_CONFIG_VALUE_BYTES: usize = 2048;
const MIN_RSA_BITS: usize = 2048;
const MAX_RSA_BITS: usize = 8192;
const UNKNOWN_KID_REFRESH_COOLDOWN: Duration = Duration::from_secs(30);
const CLOCK_LEEWAY_SECONDS: u64 = 30;

/// Algoritmo de firma aceptado. Cada uno exige su tipo de clave en el JWKS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum JwtAlgorithm {
    /// `EdDSA` con claves OKP/Ed25519 (Better Auth).
    EdDsa,
    /// `RS256` con claves RSA de 2048 a 8192 bits (Cognito, Auth0, Keycloak, Entra ID…).
    Rs256,
    /// `ES256` con claves EC P-256.
    Es256,
}

impl JwtAlgorithm {
    fn jwt(self) -> Algorithm {
        match self {
            Self::EdDsa => Algorithm::EdDSA,
            Self::Rs256 => Algorithm::RS256,
            Self::Es256 => Algorithm::ES256,
        }
    }

    /// Nombre en `alg` y en `AUTH_JWT_ALGORITHM`.
    pub fn name(self) -> &'static str {
        match self {
            Self::EdDsa => "EdDSA",
            Self::Rs256 => "RS256",
            Self::Es256 => "ES256",
        }
    }

    fn key_type(self) -> &'static str {
        match self {
            Self::EdDsa => "OKP",
            Self::Rs256 => "RSA",
            Self::Es256 => "EC",
        }
    }
}

impl FromStr for JwtAlgorithm {
    type Err = ConfigError;

    /// Nombre exacto: `EdDSA`, `RS256` o `ES256`.
    fn from_str(value: &str) -> Result<Self, ConfigError> {
        [Self::EdDsa, Self::Rs256, Self::Es256]
            .into_iter()
            .find(|algorithm| algorithm.name() == value)
            .ok_or_else(|| {
                ConfigError::of(
                    "AUTH_JWT_ALGORITHM",
                    "AUTH_JWT_ALGORITHM debe ser EdDSA, RS256 o ES256",
                )
            })
    }
}

/// Claim que identifica a la aplicación destinataria del token.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Audience {
    /// `aud` debe contener este valor (estándar; ID tokens de Cognito).
    Aud(String),
    /// `client_id` debe ser exactamente este valor; `aud` no se comprueba. Para emisores
    /// cuyos access tokens no llevan `aud`, como Cognito.
    ClientId(String),
}

impl Audience {
    fn value(&self) -> &str {
        match self {
            Self::Aud(value) | Self::ClientId(value) => value,
        }
    }
}

/// Nombres de los claims del perfil opcional ([`AuthProfile`]).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ProfileClaims {
    pub name: String,
    pub email: String,
}

impl Default for ProfileClaims {
    fn default() -> Self {
        Self {
            name: "name".into(),
            email: "email".into(),
        }
    }
}

/// Tipo de token de Cognito que acepta la API; ver [`JwtConfig::cognito`].
#[cfg(feature = "auth-cognito")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CognitoTokenUse {
    /// Access token (`token_use=access`, `client_id`): el recomendado por AWS para APIs. No
    /// lleva `name` ni `email` salvo que los añada un trigger *pre token generation*.
    Access,
    /// ID token (`token_use=id`, `aud`): incluye los atributos del usuario.
    Id,
}

/// Configuración del verificador. Se valida sin acceder a la red.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct JwtConfig {
    pub algorithm: JwtAlgorithm,
    /// Valor exacto de `iss`.
    pub issuer: String,
    pub audience: Audience,
    /// HTTPS, salvo HTTP a loopback para desarrollo. Nunca se usan URLs del token.
    pub jwks_url: String,
    pub profile_claims: ProfileClaims,
    /// Claims de texto que deben tener exactamente ese valor (p. ej. `token_use`).
    pub expected_claims: Vec<(String, String)>,
    /// Vida de las claves en caché: 5–3600 s.
    pub cache_ttl: Duration,
    /// Tiempo máximo de cada descarga del JWKS: hasta 60 s.
    pub request_timeout: Duration,
}

impl JwtConfig {
    /// Configuración con perfil `name`/`email`, caché de 300 s y descarga de 5 s.
    pub fn new(
        algorithm: JwtAlgorithm,
        issuer: impl Into<String>,
        audience: Audience,
        jwks_url: impl Into<String>,
    ) -> Self {
        Self {
            algorithm,
            issuer: issuer.into(),
            audience,
            jwks_url: jwks_url.into(),
            profile_claims: ProfileClaims::default(),
            expected_claims: Vec::new(),
            cache_ttl: Duration::from_secs(300),
            request_timeout: Duration::from_secs(5),
        }
    }

    /// Better Auth (plugin JWT): EdDSA/Ed25519 y `aud`.
    #[cfg(feature = "auth-better-auth-jwt")]
    pub fn better_auth(
        issuer: impl Into<String>,
        audience: impl Into<String>,
        jwks_url: impl Into<String>,
    ) -> Self {
        Self::new(
            JwtAlgorithm::EdDsa,
            issuer,
            Audience::Aud(audience.into()),
            jwks_url,
        )
    }

    /// Amazon Cognito: RS256, issuer y JWKS derivados del user pool, cliente comprobado en
    /// `client_id` (access) o `aud` (ID) y `token_use` exacto.
    ///
    /// `user_pool_id` tiene la forma `<región>_<id>`, p. ej. `eu-west-1_AbCdEf123`.
    #[cfg(feature = "auth-cognito")]
    pub fn cognito(
        user_pool_id: &str,
        client_id: &str,
        token_use: CognitoTokenUse,
    ) -> Result<Self, ConfigError> {
        let region = user_pool_id
            .split_once('_')
            .filter(|(region, id)| {
                is_aws_region(region)
                    && !id.is_empty()
                    && id.len() <= 55
                    && id.bytes().all(|b| b.is_ascii_alphanumeric())
            })
            .map(|(region, _)| region)
            .ok_or_else(|| {
                ConfigError::of(
                    "AUTH_COGNITO_USER_POOL_ID",
                    "AUTH_COGNITO_USER_POOL_ID debe tener la forma <región>_<id>",
                )
            })?;
        ensure_config!(
            !client_id.is_empty()
                && client_id.len() <= 128
                && client_id.bytes().all(|b| b.is_ascii_alphanumeric()),
            "AUTH_COGNITO_CLIENT_ID",
            "AUTH_COGNITO_CLIENT_ID no es válido"
        );
        let issuer = format!("https://cognito-idp.{region}.amazonaws.com/{user_pool_id}");
        let (audience, token_use) = match token_use {
            CognitoTokenUse::Access => (Audience::ClientId(client_id.into()), "access"),
            CognitoTokenUse::Id => (Audience::Aud(client_id.into()), "id"),
        };
        let mut config = Self::new(
            JwtAlgorithm::Rs256,
            issuer.clone(),
            audience,
            format!("{issuer}/.well-known/jwks.json"),
        );
        config.expected_claims = vec![("token_use".into(), token_use.into())];
        Ok(config)
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        let bounded =
            |value: &str| !value.trim().is_empty() && value.len() <= MAX_CONFIG_VALUE_BYTES;
        ensure_config!(
            bounded(&self.issuer),
            "AUTH_ISSUER",
            "AUTH_ISSUER no es válido"
        );
        ensure_config!(
            bounded(self.audience.value()),
            "AUTH_AUDIENCE",
            "la audiencia del JWT no es válida"
        );
        let claim_name = |name: &str| !name.is_empty() && name.len() <= 256;
        if !(claim_name(&self.profile_claims.name) && claim_name(&self.profile_claims.email)) {
            return Err(ConfigError::new("los claims del perfil deben tener nombre"));
        };
        if !(self
            .expected_claims
            .iter()
            .all(|(name, value)| claim_name(name) && bounded(value)))
        {
            return Err(ConfigError::new(
                "los claims esperados deben tener nombre y valor",
            ));
        };
        ensure_config!(
            self.cache_ttl >= Duration::from_secs(5) && self.cache_ttl <= Duration::from_secs(3600),
            "AUTH_JWKS_CACHE_SECONDS",
            "AUTH_JWKS_CACHE_SECONDS debe estar entre 5 y 3600"
        );
        ensure_config!(
            !self.request_timeout.is_zero() && self.request_timeout <= Duration::from_secs(60),
            "AUTH_HTTP_TIMEOUT_SECONDS",
            "AUTH_HTTP_TIMEOUT_SECONDS debe estar entre 1 y 60"
        );

        let url = reqwest::Url::parse(&self.jwks_url)
            .map_err(|_| ConfigError::of("AUTH_JWKS_URL", "AUTH_JWKS_URL no es válida"))?;
        ensure_config!(
            url.username().is_empty() && url.password().is_none(),
            "AUTH_JWKS_URL",
            "AUTH_JWKS_URL no debe contener credenciales"
        );
        ensure_config!(
            url.query().is_none() && url.fragment().is_none(),
            "AUTH_JWKS_URL",
            "AUTH_JWKS_URL no debe contener query ni fragmento"
        );
        let local_http =
            url.scheme() == "http" && is_loopback_host(url.host_str().unwrap_or_default());
        ensure_config!(
            url.scheme() == "https" || local_http,
            "AUTH_JWKS_URL",
            "AUTH_JWKS_URL debe usar HTTPS, salvo HTTP a loopback"
        );
        ensure_config!(
            url.host_str().is_some(),
            "AUTH_JWKS_URL",
            "AUTH_JWKS_URL debe tener host"
        );
        Ok(())
    }
}

#[cfg(feature = "auth-cognito")]
fn is_aws_region(region: &str) -> bool {
    // `eu-west-1`, `us-gov-west-1`, `ap-southeast-5`…
    let parts: Vec<&str> = region.split('-').collect();
    parts.len() >= 3
        && parts[0].len() == 2
        && parts[..parts.len() - 1]
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_lowercase()))
        && parts[parts.len() - 1].bytes().all(|b| b.is_ascii_digit())
        && !parts[parts.len() - 1].is_empty()
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// Provider que verifica `Authorization: Bearer` con [`JwtConfig`].
///
/// [`JwtProvider::new`] descarga el JWKS: un emisor inaccesible detiene el arranque. Después,
/// las claves se refrescan al caducar la caché o ante un `kid` desconocido (como mucho una
/// vez cada 30 s), con una sola descarga simultánea.
#[derive(Clone)]
pub struct JwtProvider {
    config: JwtConfig,
    validation: Validation,
    client: reqwest::Client,
    cache: std::sync::Arc<Mutex<KeyCache>>,
    refresh: std::sync::Arc<Mutex<()>>,
}

struct KeyCache {
    keys: HashMap<String, DecodingKey>,
    fetched_at: Instant,
    last_unknown_refresh: Instant,
    failed_refresh_at: Option<Instant>,
}

impl JwtProvider {
    /// Valida la configuración ([`crate::Error::Configuration`]) y descarga el JWKS
    /// ([`crate::Error::AuthenticationUnavailable`] si no responde o no tiene claves válidas).
    pub async fn new(config: JwtConfig) -> Result<Self, crate::Error> {
        config.validate()?;
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(config.request_timeout)
            .build()
            .map_err(|error| crate::Error::Runtime(error.into()))?;
        let keys = fetch_keys(&client, &config.jwks_url, config.algorithm)
            .await
            .map_err(crate::Error::AuthenticationUnavailable)?;
        let now = Instant::now();
        Ok(Self {
            validation: validation(&config),
            config,
            client,
            cache: std::sync::Arc::new(Mutex::new(KeyCache {
                keys,
                fetched_at: now,
                // Permit an immediate refresh for a genuinely rotated key after startup.
                last_unknown_refresh: now.checked_sub(UNKNOWN_KID_REFRESH_COOLDOWN).unwrap_or(now),
                failed_refresh_at: None,
            })),
            refresh: std::sync::Arc::new(Mutex::new(())),
        })
    }

    async fn key_for(&self, kid: &str) -> Result<DecodingKey, ApiError> {
        {
            let cache = self.cache.lock().await;
            if cache.fetched_at.elapsed() < self.config.cache_ttl {
                if let Some(key) = cache.keys.get(kid) {
                    return Ok(key.clone());
                }
                if cache.last_unknown_refresh.elapsed() < UNKNOWN_KID_REFRESH_COOLDOWN {
                    return Err(ApiError::Unauthorized);
                }
            }
        }

        let _refresh_guard = self.refresh.lock().await;
        {
            let mut cache = self.cache.lock().await;
            let expired = cache.fetched_at.elapsed() >= self.config.cache_ttl;
            if !expired {
                if let Some(key) = cache.keys.get(kid) {
                    return Ok(key.clone());
                }
                if cache.last_unknown_refresh.elapsed() < UNKNOWN_KID_REFRESH_COOLDOWN {
                    return Err(ApiError::Unauthorized);
                }
                cache.last_unknown_refresh = Instant::now();
            } else if cache
                .failed_refresh_at
                .is_some_and(|failed| failed.elapsed() < UNKNOWN_KID_REFRESH_COOLDOWN)
            {
                return Err(ApiError::AuthenticationUnavailable);
            }
            // Proteger también la cancelación de una petición durante el I/O:
            // solo un refresco completado correctamente limpia este backoff.
            cache.failed_refresh_at = Some(Instant::now());
        }

        match fetch_keys(&self.client, &self.config.jwks_url, self.config.algorithm).await {
            Ok(keys) => {
                let mut cache = self.cache.lock().await;
                cache.keys = keys;
                let now = Instant::now();
                cache.fetched_at = now;
                cache.last_unknown_refresh = now;
                cache.failed_refresh_at = None;
            }
            Err(error) => {
                tracing::warn!(
                    error = crate::error::describe(&error),
                    "No se pudo refrescar el JWKS"
                );
                self.cache.lock().await.failed_refresh_at = Some(Instant::now());
                return Err(ApiError::AuthenticationUnavailable);
            }
        }
        self.cache
            .lock()
            .await
            .keys
            .get(kid)
            .cloned()
            .ok_or(ApiError::Unauthorized)
    }
}

impl AuthenticationProvider for JwtProvider {
    async fn authenticate(&self, parts: &Parts) -> Result<Option<AuthIdentity>, ApiError> {
        let Some(token) = bearer_token(parts)? else {
            return Ok(None);
        };
        let (_, claims) = self.verified_claims(token, &self.validation).await?;
        self.identity(&claims, true)
            .ok_or(ApiError::Unauthorized)
            .map(Some)
    }
}

impl JwtProvider {
    /// Cabecera y claims de un token firmado con el algoritmo y las claves configurados y
    /// válido según `validation` (`exp`, `nbf`, `iss`, `aud`).
    async fn verified_claims(
        &self,
        token: &str,
        validation: &Validation,
    ) -> Result<(Header, Map<String, Value>), ApiError> {
        let header = decode_header(token).map_err(|_| ApiError::Unauthorized)?;
        if header.alg != self.config.algorithm.jwt() {
            return Err(ApiError::Unauthorized);
        }
        let kid = header
            .kid
            .as_deref()
            .filter(|kid| !kid.is_empty() && kid.len() <= 256)
            .ok_or(ApiError::Unauthorized)?;
        let key = self.key_for(kid).await?;
        let claims = decode::<Map<String, Value>>(token, &key, validation)
            .map_err(|_| ApiError::Unauthorized)?
            .claims;
        Ok((header, claims))
    }

    /// Verificador de access tokens OAuth emitidos para `resource` (RFC 8707/9068), con el
    /// mismo issuer, algoritmo y caché de claves que este provider. Lo usa el servidor MCP.
    #[cfg(feature = "mcp")]
    pub(crate) fn resource_verifier(&self, resource: &str) -> ResourceVerifier {
        let mut validation = validation(&self.config);
        validation.validate_aud = true;
        validation.set_audience(&[resource]);
        validation.required_spec_claims.insert("aud".into());
        ResourceVerifier {
            provider: self.clone(),
            validation,
        }
    }

    /// El issuer exacto que firma los tokens.
    #[cfg(feature = "mcp")]
    pub(crate) fn issuer(&self) -> &str {
        &self.config.issuer
    }

    /// Identidad de los claims ya verificados por firma, `exp`, `nbf`, `iss` y `aud`.
    ///
    /// `check_client` aplica [`Audience::ClientId`]; un access token para otro recurso lo
    /// emite el cliente OAuth que lo pidió, así que allí no se comprueba.
    fn identity(&self, claims: &Map<String, Value>, check_client: bool) -> Option<AuthIdentity> {
        // Ausente → `None`; presente con otro tipo → token rechazado.
        let text = |name: &str| -> Result<Option<String>, ()> {
            match claims.get(name) {
                None => Ok(None),
                Some(Value::String(value)) => Ok(Some(value.clone())),
                Some(_) => Err(()),
            }
        };
        let issuer = text("iss").ok()??;
        let subject = text("sub").ok()??;
        let issued_at = claims.get("iat")?.as_u64()?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        if issuer != self.config.issuer || issued_at > now.saturating_add(CLOCK_LEEWAY_SECONDS) {
            return None;
        }
        if check_client
            && let Audience::ClientId(client_id) = &self.config.audience
            && text("client_id").ok()?.as_deref() != Some(client_id)
        {
            return None;
        }
        if !self
            .config
            .expected_claims
            .iter()
            .all(|(name, value)| claims.get(name).and_then(Value::as_str) == Some(value))
        {
            return None;
        }
        let profile = AuthProfile::from_claims(
            text(&self.config.profile_claims.name).ok()?,
            text(&self.config.profile_claims.email).ok()?,
        )
        .ok()?;
        AuthIdentity::new(issuer, subject, profile).ok()
    }
}

/// Verificador de access tokens de un recurso; ver [`JwtProvider::resource_verifier`].
#[cfg(feature = "mcp")]
#[derive(Clone)]
pub(crate) struct ResourceVerifier {
    provider: JwtProvider,
    validation: Validation,
}

#[cfg(feature = "mcp")]
impl ResourceVerifier {
    /// Exige, además de firma, issuer y caducidad: `aud` con el recurso, cabecera
    /// `typ: at+jwt` (RFC 9068, para no aceptar ID tokens ni JWT de sesión) y un usuario
    /// como `sub`. Un token `client_credentials` lleva el cliente como `sub` (RFC 9068
    /// §2.2): no representa a ningún usuario y se rechaza.
    pub(crate) async fn verify(&self, token: &str) -> Result<crate::mcp::VerifiedToken, ApiError> {
        let (header, claims) = self
            .provider
            .verified_claims(token, &self.validation)
            .await?;
        let access_token = header.typ.as_deref().is_some_and(|typ| {
            typ.eq_ignore_ascii_case("at+jwt") || typ.eq_ignore_ascii_case("application/at+jwt")
        });
        if !access_token {
            return Err(ApiError::Unauthorized);
        }
        let identity = self
            .provider
            .identity(&claims, false)
            .ok_or(ApiError::Unauthorized)?;
        match claims.get("client_id") {
            Some(Value::String(client)) if *client == identity.subject => {
                return Err(ApiError::Unauthorized);
            }
            None | Some(Value::String(_)) => {}
            Some(_) => return Err(ApiError::Unauthorized),
        }
        let scopes = match claims.get("scope") {
            None => Vec::new(),
            Some(Value::String(scope)) => scope.split_ascii_whitespace().map(Into::into).collect(),
            Some(_) => return Err(ApiError::Unauthorized),
        };
        Ok(crate::mcp::VerifiedToken { identity, scopes })
    }
}

fn validation(config: &JwtConfig) -> Validation {
    let mut validation = Validation::new(config.algorithm.jwt());
    validation.leeway = CLOCK_LEEWAY_SECONDS;
    validation.validate_nbf = true;
    validation.set_issuer(&[config.issuer.as_str()]);
    validation
        .required_spec_claims
        .extend(["iss".into(), "sub".into()]);
    match &config.audience {
        Audience::Aud(audience) => {
            validation.set_audience(&[audience.as_str()]);
            validation.required_spec_claims.insert("aud".into());
        }
        // `client_id` se comprueba en `identity`.
        Audience::ClientId(_) => validation.validate_aud = false,
    }
    validation
}

async fn fetch_keys(
    client: &reqwest::Client,
    url: &str,
    algorithm: JwtAlgorithm,
) -> anyhow::Result<HashMap<String, DecodingKey>> {
    let mut response = client.get(url).send().await?.error_for_status()?;
    anyhow::ensure!(
        response.status().is_success(),
        "JWKS endpoint returned a non-success status"
    );
    if response
        .content_length()
        .is_some_and(|len| len > MAX_JWKS_BYTES as u64)
    {
        anyhow::bail!("JWKS response exceeds size limit");
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        anyhow::ensure!(
            body.len() + chunk.len() <= MAX_JWKS_BYTES,
            "JWKS response exceeds size limit"
        );
        body.extend_from_slice(&chunk);
    }
    let document: Value = serde_json::from_slice(&body)?;
    let keys = document
        .get("keys")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("JWKS keys must be an array"))?;
    anyhow::ensure!(keys.len() <= MAX_JWKS_KEYS, "JWKS contains too many keys");
    let mut output = HashMap::new();
    for value in keys {
        if !applicable_key(value, algorithm) {
            continue;
        }
        let jwk: Jwk = serde_json::from_value(value.clone())?;
        let kid = jwk
            .common
            .key_id
            .as_deref()
            .filter(|kid| !kid.is_empty() && kid.len() <= 256)
            .ok_or_else(|| anyhow::anyhow!("applicable JWKS key has invalid kid"))?;
        anyhow::ensure!(!output.contains_key(kid), "duplicate applicable JWKS kid");
        let key = validated_decoding_key(&jwk, algorithm)?;
        output.insert(kid.to_owned(), key);
    }
    anyhow::ensure!(
        !output.is_empty(),
        "JWKS contains no applicable {} signing keys",
        algorithm.name()
    );
    Ok(output)
}

/// Si la clave sirve para verificar `algorithm`. Las demás (otro tipo, curva o `alg`, uso de
/// cifrado) se ignoran: un JWKS puede publicar claves para otros fines. Una clave aplicable
/// pero mal formada o débil hace fallar la descarga completa.
fn applicable_key(value: &Value, algorithm: JwtAlgorithm) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    let text = |name: &str| object.get(name).and_then(Value::as_str);
    if text("kty") != Some(algorithm.key_type()) {
        return false;
    }
    if object
        .get("use")
        .is_some_and(|usage| usage.as_str() != Some("sig"))
    {
        return false;
    }
    if let Some(ops) = object.get("key_ops")
        && !ops
            .as_array()
            .is_some_and(|ops| ops.iter().any(|op| op.as_str() == Some("verify")))
    {
        return false;
    }
    if object
        .get("alg")
        .is_some_and(|alg| alg.as_str() != Some(algorithm.name()))
    {
        return false;
    }
    match algorithm {
        JwtAlgorithm::EdDsa => text("crv") == Some("Ed25519"),
        JwtAlgorithm::Es256 => text("crv") == Some("P-256"),
        JwtAlgorithm::Rs256 => true,
    }
}

fn validated_decoding_key(jwk: &Jwk, algorithm: JwtAlgorithm) -> anyhow::Result<DecodingKey> {
    match (&jwk.algorithm, algorithm) {
        (AlgorithmParameters::OctetKeyPair(params), JwtAlgorithm::EdDsa) => {
            anyhow::ensure!(
                params.curve == EllipticCurve::Ed25519,
                "EdDSA key must use Ed25519"
            );
            anyhow::ensure!(
                canonical(&params.x)?.len() == 32,
                "Ed25519 public key must be exactly 32 bytes"
            );
        }
        (AlgorithmParameters::EllipticCurve(params), JwtAlgorithm::Es256) => {
            anyhow::ensure!(
                params.curve == EllipticCurve::P256,
                "ES256 key must use P-256"
            );
            anyhow::ensure!(
                canonical(&params.x)?.len() == 32 && canonical(&params.y)?.len() == 32,
                "P-256 coordinates must be exactly 32 bytes"
            );
        }
        (AlgorithmParameters::RSA(params), JwtAlgorithm::Rs256) => {
            let modulus = canonical(&params.n)?;
            anyhow::ensure!(
                modulus.first().is_some_and(|byte| *byte != 0),
                "RSA modulus must not have leading zeros"
            );
            let bits = modulus.len() * 8 - modulus[0].leading_zeros() as usize;
            anyhow::ensure!(
                (MIN_RSA_BITS..=MAX_RSA_BITS).contains(&bits),
                "RSA key must have between 2048 and 8192 bits"
            );
            let exponent = canonical(&params.e)?;
            anyhow::ensure!(
                !exponent.is_empty()
                    && exponent.len() <= 8
                    && exponent[0] != 0
                    && exponent[exponent.len() - 1] & 1 == 1
                    && exponent != [1],
                "RSA exponent is not valid"
            );
        }
        _ => anyhow::bail!("applicable JWKS key has unsupported key type"),
    }
    Ok(DecodingKey::from_jwk(jwk)?)
}

/// Base64url sin relleno y en forma canónica.
fn canonical(value: &str) -> anyhow::Result<Vec<u8>> {
    let decoded = URL_SAFE_NO_PAD.decode(value)?;
    anyhow::ensure!(
        URL_SAFE_NO_PAD.encode(&decoded) == value,
        "JWK values must be canonical base64url"
    );
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Router,
        body::Body,
        extract::State,
        http::{
            Response, StatusCode,
            header::{AUTHORIZATION, LOCATION},
        },
        routing::get,
    };
    use std::sync::{
        RwLock,
        atomic::{AtomicUsize, Ordering},
    };

    fn config(url: &str) -> JwtConfig {
        let mut config = JwtConfig::new(
            JwtAlgorithm::EdDsa,
            "https://auth.example",
            Audience::Aud("api".into()),
            url,
        );
        config.cache_ttl = Duration::from_secs(60);
        config
    }

    #[derive(Clone)]
    struct MockJwks {
        body: std::sync::Arc<RwLock<Vec<u8>>>,
        status: std::sync::Arc<RwLock<StatusCode>>,
        redirect: std::sync::Arc<RwLock<Option<String>>>,
        requests: std::sync::Arc<AtomicUsize>,
        stall: std::sync::Arc<std::sync::atomic::AtomicBool>,
        started: std::sync::Arc<tokio::sync::Notify>,
        release: std::sync::Arc<tokio::sync::Notify>,
    }

    struct MockServer {
        url: String,
        state: MockJwks,
        task: tokio::task::JoinHandle<()>,
    }

    impl Drop for MockServer {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    async fn mock_server(body: serde_json::Value) -> MockServer {
        let state = MockJwks {
            body: std::sync::Arc::new(RwLock::new(serde_json::to_vec(&body).unwrap())),
            status: std::sync::Arc::new(RwLock::new(StatusCode::OK)),
            redirect: std::sync::Arc::new(RwLock::new(None)),
            requests: std::sync::Arc::new(AtomicUsize::new(0)),
            stall: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            started: std::sync::Arc::new(tokio::sync::Notify::new()),
            release: std::sync::Arc::new(tokio::sync::Notify::new()),
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = Router::new()
            .route("/keys", get(mock_response))
            .route("/evil", get(mock_response))
            .with_state(state.clone());
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        MockServer {
            url: format!("http://{address}/keys"),
            state,
            task,
        }
    }

    async fn mock_response(State(state): State<MockJwks>) -> Response<Body> {
        state.requests.fetch_add(1, Ordering::SeqCst);
        if state.stall.load(Ordering::SeqCst) {
            state.started.notify_one();
            state.release.notified().await;
        }
        let status = *state.status.read().unwrap();
        let mut response = Response::builder().status(status);
        if let Some(location) = state.redirect.read().unwrap().clone() {
            response = response.header(LOCATION, location);
        }
        response
            .body(Body::from(state.body.read().unwrap().clone()))
            .unwrap()
    }

    fn fixture_jwk(kid: &str) -> serde_json::Value {
        ed_jwk(kid)
    }

    fn fixture_jwks(kid: &str) -> serde_json::Value {
        serde_json::json!({"keys":[fixture_jwk(kid)]})
    }

    fn ed_encoding_key() -> jsonwebtoken::EncodingKey {
        jsonwebtoken::EncodingKey::from_ed_pem(include_bytes!(
            "jwt/tests/fixtures/ed25519-private.pem"
        ))
        .unwrap()
    }

    fn ed_jwk(kid: &str) -> serde_json::Value {
        serde_json::json!({"kty":"OKP", "crv":"Ed25519", "x":"pu6f8SrPGnFHhQgfOGTN33idLdGpw7oMXynAisjZQKU", "kid":kid, "use":"sig", "alg":"EdDSA"})
    }

    fn ed_token(kid: &str, claims: &serde_json::Value) -> String {
        let header = jsonwebtoken::Header {
            alg: Algorithm::EdDSA,
            kid: Some(kid.to_owned()),
            ..Default::default()
        };
        jsonwebtoken::encode(&header, claims, &ed_encoding_key()).unwrap()
    }

    fn fixture_token(kid: &str, extra_header: Option<(&str, &str)>) -> String {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let claims = serde_json::json!({"iss":"https://auth.example", "aud":"api", "sub":"account", "iat":now, "exp":now + 300});
        let mut header = jsonwebtoken::Header {
            alg: Algorithm::EdDSA,
            kid: Some(kid.to_owned()),
            ..Default::default()
        };
        if let Some(("jku", value)) = extra_header {
            header.jku = Some(value.to_owned());
        }
        jsonwebtoken::encode(&header, &claims, &ed_encoding_key()).unwrap()
    }

    fn bearer_parts(token: &str) -> Parts {
        let mut parts = axum::http::Request::new(()).into_parts().0;
        parts
            .headers
            .insert(AUTHORIZATION, format!("Bearer {token}").parse().unwrap());
        parts
    }

    #[test]
    fn accepts_https_and_loopback_http_only() {
        assert!(config("https://auth.example/keys").validate().is_ok());
        assert!(config("http://127.0.0.1:8080/keys").validate().is_ok());
        assert!(config("http://localhost/keys").validate().is_ok());
        assert!(config("http://example.com/keys").validate().is_err());
        assert!(
            config("https://user:secret@auth.example/keys")
                .validate()
                .is_err()
        );
        assert!(
            config("https://auth.example/keys?token=secret")
                .validate()
                .is_err()
        );
        assert!(
            config("https://auth.example/keys#fragment")
                .validate()
                .is_err()
        );
    }

    #[test]
    fn rejects_unbounded_cache_settings() {
        let mut cfg = config("https://auth.example/keys");
        cfg.cache_ttl = Duration::from_secs(3601);
        assert!(cfg.validate().is_err());
        cfg.cache_ttl = Duration::from_secs(4);
        assert!(cfg.validate().is_err());
        cfg.cache_ttl = Duration::from_secs(60);
        cfg.request_timeout = Duration::ZERO;
        assert!(cfg.validate().is_err());
    }

    #[tokio::test]
    async fn local_jwks_fetch_cache_rotation_and_unknown_kid_cooldown() {
        let server = mock_server(fixture_jwks("key-1")).await;
        let provider = JwtProvider::new(config(&server.url)).await.unwrap();
        assert_eq!(server.state.requests.load(Ordering::SeqCst), 1);

        let token = fixture_token("key-1", Some(("jku", "http://127.0.0.1:9/attacker")));
        let mut parts = bearer_parts(&token);
        parts
            .headers
            .insert(AUTHORIZATION, format!("bEaReR {token}").parse().unwrap());
        assert!(provider.authenticate(&parts).await.is_ok());
        assert!(provider.authenticate(&parts).await.is_ok());
        assert_eq!(server.state.requests.load(Ordering::SeqCst), 1);

        *server.state.body.write().unwrap() = serde_json::to_vec(&fixture_jwks("key-2")).unwrap();
        let parts = bearer_parts(&fixture_token("key-2", None));
        assert!(provider.authenticate(&parts).await.is_ok());
        assert_eq!(server.state.requests.load(Ordering::SeqCst), 2);

        let parts = bearer_parts(&fixture_token("other-unknown-kid", None));
        assert!(matches!(
            provider.authenticate(&parts).await,
            Err(ApiError::Unauthorized)
        ));
        assert_eq!(server.state.requests.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn rejects_non_eddsa_headers_before_any_key_refresh() {
        let server = mock_server(fixture_jwks("key-1")).await;
        let provider = JwtProvider::new(config(&server.url)).await.unwrap();
        let original = fixture_token("unknown-key", None);
        let requests = server.state.requests.load(Ordering::SeqCst);
        for algorithm in ["RS256", "HS256", "ES256", "none"] {
            let token = token_with_algorithm(&original, algorithm);
            assert!(matches!(
                provider.authenticate(&bearer_parts(&token)).await,
                Err(ApiError::Unauthorized)
            ));
            assert_eq!(server.state.requests.load(Ordering::SeqCst), requests);
        }
    }

    #[tokio::test]
    async fn verifies_ed25519_tokens_and_rejects_claim_and_signature_failures() {
        let cfg = config("https://auth.example/keys");
        let provider = test_provider_with_config(cfg);
        let jwk: Jwk = serde_json::from_value(ed_jwk("ed-key")).unwrap();
        provider
            .cache
            .lock()
            .await
            .keys
            .insert("ed-key".into(), DecodingKey::from_jwk(&jwk).unwrap());
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let valid = serde_json::json!({"iss":"https://auth.example", "aud":"api", "sub":"account", "iat":now, "exp":now + 300});
        assert!(
            provider
                .authenticate(&bearer_parts(&ed_token("ed-key", &valid)))
                .await
                .is_ok()
        );
        let mut invalid_signature = ed_token("ed-key", &valid).into_bytes();
        let last = invalid_signature.len() - 1;
        invalid_signature[last] = if invalid_signature[last] == b'A' {
            b'B'
        } else {
            b'A'
        };
        assert!(matches!(
            provider
                .authenticate(&bearer_parts(
                    &String::from_utf8(invalid_signature).unwrap()
                ))
                .await,
            Err(ApiError::Unauthorized)
        ));
        for (field, value) in [
            ("exp", serde_json::json!(now - 60)),
            ("iss", serde_json::json!("other")),
            ("aud", serde_json::json!("other")),
        ] {
            let mut claims = valid.clone();
            claims[field] = value;
            assert!(matches!(
                provider
                    .authenticate(&bearer_parts(&ed_token("ed-key", &claims)))
                    .await,
                Err(ApiError::Unauthorized)
            ));
        }
    }

    /// Clave aceptada para `algorithm` o motivo del rechazo (`None`: se ignora).
    fn accepted(value: serde_json::Value, algorithm: JwtAlgorithm) -> Option<anyhow::Result<()>> {
        applicable_key(&value, algorithm).then(|| {
            let jwk: Jwk = serde_json::from_value(value)?;
            validated_decoding_key(&jwk, algorithm).map(|_| ())
        })
    }

    #[test]
    fn ed_only_jwks_metadata_and_key_shape_are_strict() {
        let valid = ed_jwk("ed");
        assert!(
            accepted(valid.clone(), JwtAlgorithm::EdDsa)
                .unwrap()
                .is_ok()
        );
        let mut no_jwk_algorithm = valid.clone();
        no_jwk_algorithm.as_object_mut().unwrap().remove("alg");
        assert!(
            accepted(no_jwk_algorithm, JwtAlgorithm::EdDsa)
                .unwrap()
                .is_ok()
        );
        // Claves para otros fines: se ignoran sin invalidar el resto del JWKS.
        for (field, value) in [
            ("crv", serde_json::json!("Ed448")),
            ("alg", serde_json::json!("RS256")),
            ("use", serde_json::json!("enc")),
            ("key_ops", serde_json::json!(["sign"])),
        ] {
            let mut other = valid.clone();
            other[field] = value;
            assert!(accepted(other, JwtAlgorithm::EdDsa).is_none(), "{field}");
        }
        // Claves aplicables mal formadas: error.
        for x in ["AQ", "pu6f8SrPGnFHhQgfOGTN33idLdGpw7oMXynAisjZQKU="] {
            let mut invalid = valid.clone();
            invalid["x"] = serde_json::json!(x);
            assert!(accepted(invalid, JwtAlgorithm::EdDsa).unwrap().is_err());
        }
        assert!(accepted(serde_json::json!({"kty":"RSA"}), JwtAlgorithm::EdDsa).is_none());
        assert!(accepted(serde_json::json!({"kty":"oct"}), JwtAlgorithm::EdDsa).is_none());
        // La clave Ed25519 no sirve para los otros algoritmos.
        assert!(accepted(valid.clone(), JwtAlgorithm::Rs256).is_none());
        assert!(accepted(valid, JwtAlgorithm::Es256).is_none());
    }

    #[tokio::test]
    async fn failed_expiry_refresh_is_cooled_down_and_never_uses_stale_key() {
        let server = mock_server(fixture_jwks("key-1")).await;
        let provider = JwtProvider::new(config(&server.url)).await.unwrap();
        provider.cache.lock().await.fetched_at = Instant::now() - Duration::from_secs(61);
        *server.state.status.write().unwrap() = StatusCode::SERVICE_UNAVAILABLE;
        let parts = bearer_parts(&fixture_token("key-1", None));

        assert!(matches!(
            provider.authenticate(&parts).await,
            Err(ApiError::AuthenticationUnavailable)
        ));
        assert_eq!(server.state.requests.load(Ordering::SeqCst), 2);
        assert!(matches!(
            provider.authenticate(&parts).await,
            Err(ApiError::AuthenticationUnavailable)
        ));
        assert_eq!(server.state.requests.load(Ordering::SeqCst), 2);

        *server.state.status.write().unwrap() = StatusCode::OK;
        provider.cache.lock().await.failed_refresh_at =
            Some(Instant::now() - UNKNOWN_KID_REFRESH_COOLDOWN);
        assert!(provider.authenticate(&parts).await.is_ok());
        assert_eq!(server.state.requests.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn concurrent_expiry_refresh_is_singleflight() {
        let server = mock_server(fixture_jwks("key-1")).await;
        let provider = JwtProvider::new(config(&server.url)).await.unwrap();
        provider.cache.lock().await.fetched_at = Instant::now() - Duration::from_secs(61);
        let token = fixture_token("key-1", None);
        let mut tasks = Vec::new();
        for _ in 0..12 {
            let provider = provider.clone();
            let parts = bearer_parts(&token);
            tasks.push(tokio::spawn(
                async move { provider.authenticate(&parts).await },
            ));
        }
        for task in tasks {
            assert!(task.await.unwrap().is_ok());
        }
        assert_eq!(server.state.requests.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn cancelled_refresh_keeps_backoff_and_does_not_accept_expired_keys() {
        let server = mock_server(fixture_jwks("key-1")).await;
        let provider = JwtProvider::new(config(&server.url)).await.unwrap();
        provider.cache.lock().await.fetched_at = Instant::now() - Duration::from_secs(61);
        server.state.stall.store(true, Ordering::SeqCst);
        let cancelled_provider = provider.clone();
        let token = fixture_token("key-1", None);
        let parts = bearer_parts(&token);
        let task = tokio::spawn(async move { cancelled_provider.authenticate(&parts).await });
        server.state.started.notified().await;
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        let parts = bearer_parts(&token);
        let result =
            tokio::time::timeout(Duration::from_millis(250), provider.authenticate(&parts)).await;
        assert!(matches!(
            result,
            Ok(Err(ApiError::AuthenticationUnavailable))
        ));
        assert_eq!(server.state.requests.load(Ordering::SeqCst), 2);
        server.state.release.notify_one();
    }

    #[tokio::test]
    async fn fresh_known_key_authentication_does_not_wait_for_unknown_kid_fetch() {
        let server = mock_server(fixture_jwks("key-1")).await;
        let provider = JwtProvider::new(config(&server.url)).await.unwrap();
        server.state.stall.store(true, Ordering::SeqCst);
        let unknown_provider = provider.clone();
        let unknown_parts = bearer_parts(&fixture_token("not-known", None));
        let unknown_task =
            tokio::spawn(async move { unknown_provider.authenticate(&unknown_parts).await });
        server.state.started.notified().await;

        let known_parts = bearer_parts(&fixture_token("key-1", None));
        let result = tokio::time::timeout(
            Duration::from_millis(250),
            provider.authenticate(&known_parts),
        )
        .await;
        assert!(result.is_ok_and(|result| result.is_ok()));

        server.state.release.notify_one();
        assert!(matches!(
            unknown_task.await.unwrap(),
            Err(ApiError::Unauthorized)
        ));
    }

    #[tokio::test]
    async fn startup_rejects_status_redirect_limits_and_duplicate_kids() {
        let server = mock_server(fixture_jwks("key-1")).await;
        *server.state.status.write().unwrap() = StatusCode::BAD_GATEWAY;
        assert!(JwtProvider::new(config(&server.url)).await.is_err());
        *server.state.status.write().unwrap() = StatusCode::OK;

        *server.state.status.write().unwrap() = StatusCode::FOUND;
        *server.state.redirect.write().unwrap() = Some("/evil".into());
        assert!(JwtProvider::new(config(&server.url)).await.is_err());
        assert_eq!(server.state.requests.load(Ordering::SeqCst), 2);
        *server.state.status.write().unwrap() = StatusCode::OK;
        *server.state.redirect.write().unwrap() = None;

        *server.state.body.write().unwrap() = vec![b' '; MAX_JWKS_BYTES + 1];
        assert!(JwtProvider::new(config(&server.url)).await.is_err());
        *server.state.body.write().unwrap() = serde_json::to_vec(&serde_json::json!({
            "keys": vec![serde_json::json!({"kty":"oct"}); MAX_JWKS_KEYS + 1]
        }))
        .unwrap();
        assert!(JwtProvider::new(config(&server.url)).await.is_err());

        let key = fixture_jwk("duplicate");
        *server.state.body.write().unwrap() =
            serde_json::to_vec(&serde_json::json!({"keys":[key.clone(), key]})).unwrap();
        assert!(JwtProvider::new(config(&server.url)).await.is_err());

        let mut weak_key = fixture_jwk("weak");
        weak_key["x"] = serde_json::Value::String("AQ".into());
        *server.state.body.write().unwrap() =
            serde_json::to_vec(&serde_json::json!({"keys":[weak_key]})).unwrap();
        assert!(JwtProvider::new(config(&server.url)).await.is_err());
    }

    #[tokio::test]
    async fn absent_authorization_is_anonymous_but_malformed_is_rejected() {
        use axum::http::{HeaderValue, Request};
        let provider = test_provider();
        let (mut parts, _) = Request::new(()).into_parts();
        assert_eq!(provider.authenticate(&parts).await.unwrap(), None);
        parts
            .headers
            .insert(AUTHORIZATION, HeaderValue::from_static("Basic abc"));
        assert!(matches!(
            provider.authenticate(&parts).await,
            Err(ApiError::Unauthorized)
        ));
        parts
            .headers
            .insert(AUTHORIZATION, HeaderValue::from_static("Bearer "));
        assert!(matches!(
            provider.authenticate(&parts).await,
            Err(ApiError::Unauthorized)
        ));
        parts
            .headers
            .insert(AUTHORIZATION, HeaderValue::from_static("Bearer x"));
        parts
            .headers
            .append(AUTHORIZATION, HeaderValue::from_static("Bearer y"));
        assert!(matches!(
            provider.authenticate(&parts).await,
            Err(ApiError::Unauthorized)
        ));
    }

    fn test_provider() -> JwtProvider {
        test_provider_with_config(config("https://auth.example/keys"))
    }

    fn test_provider_with_config(config: JwtConfig) -> JwtProvider {
        JwtProvider {
            client: reqwest::Client::new(),
            validation: validation(&config),
            config,
            refresh: std::sync::Arc::new(Mutex::new(())),
            cache: std::sync::Arc::new(Mutex::new(KeyCache {
                keys: HashMap::new(),
                fetched_at: Instant::now(),
                last_unknown_refresh: Instant::now(),
                failed_refresh_at: None,
            })),
        }
    }

    fn signed_token(alg: Algorithm, claims: &serde_json::Value) -> String {
        let header = jsonwebtoken::Header {
            alg,
            kid: Some("key-1".into()),
            ..Default::default()
        };
        jsonwebtoken::encode(&header, claims, &ed_encoding_key()).unwrap()
    }

    fn token_with_algorithm(token: &str, algorithm: &str) -> String {
        let mut segments = token.split('.').map(str::to_owned).collect::<Vec<_>>();
        let mut header: serde_json::Value = URL_SAFE_NO_PAD
            .decode(&segments[0])
            .map(|bytes| serde_json::from_slice(&bytes).unwrap())
            .unwrap();
        header["alg"] = serde_json::json!(algorithm);
        segments[0] = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&header).unwrap());
        segments.join(".")
    }

    #[tokio::test]
    async fn verifies_ed25519_claims_and_rejects_invalid_tokens() {
        let provider = test_provider();
        let jwk: Jwk = serde_json::from_value(ed_jwk("key-1")).unwrap();
        let key = DecodingKey::from_jwk(&jwk).unwrap();
        provider.cache.lock().await.keys.insert("key-1".into(), key);

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let valid = serde_json::json!({"iss":"https://auth.example", "aud":"api", "sub":"account", "iat":now, "exp":now + 300});
        let mut parts = axum::http::Request::new(()).into_parts().0;
        parts.headers.insert(
            AUTHORIZATION,
            format!("Bearer {}", signed_token(Algorithm::EdDSA, &valid))
                .parse()
                .unwrap(),
        );
        assert_eq!(
            provider.authenticate(&parts).await.unwrap(),
            Some(AuthIdentity {
                issuer: "https://auth.example".into(),
                subject: "account".into(),
                profile: None,
            })
        );

        let valid_token = signed_token(Algorithm::EdDSA, &valid);
        let mut corrupt_token = valid_token.clone().into_bytes();
        let last = corrupt_token.len() - 1;
        corrupt_token[last] = if corrupt_token[last] == b'A' {
            b'B'
        } else {
            b'A'
        };
        parts.headers.insert(
            AUTHORIZATION,
            format!("Bearer {}", String::from_utf8(corrupt_token).unwrap())
                .parse()
                .unwrap(),
        );
        assert!(matches!(
            provider.authenticate(&parts).await,
            Err(ApiError::Unauthorized)
        ));

        let bad = [
            serde_json::json!({"iss":"other", "aud":"api", "sub":"account", "iat":now, "exp":now + 300}),
            serde_json::json!({"iss":"https://auth.example", "aud":"other", "sub":"account", "iat":now, "exp":now + 300}),
            serde_json::json!({"iss":"https://auth.example", "aud":"api", "sub":"account", "iat":now - 100, "exp":now - 60}),
            serde_json::json!({"iss":"https://auth.example", "aud":"api", "sub":"account", "iat":now + 3600, "exp":now + 7200}),
            serde_json::json!({"iss":"https://auth.example", "aud":"api", "sub":"account", "iat":now, "nbf":now + 60, "exp":now + 300}),
            serde_json::json!({"iss":"https://auth.example", "aud":"api", "iat":now, "exp":now + 300}),
            serde_json::json!({"iss":["different", "https://auth.example"], "aud":"api", "sub":"account", "iat":now, "exp":now + 300}),
        ];
        for claims in bad {
            parts.headers.insert(
                AUTHORIZATION,
                format!("Bearer {}", signed_token(Algorithm::EdDSA, &claims))
                    .parse()
                    .unwrap(),
            );
            assert!(matches!(
                provider.authenticate(&parts).await,
                Err(ApiError::Unauthorized)
            ));
        }
        for missing in ["exp", "iss", "aud", "sub", "iat"] {
            let mut claims = valid.clone();
            claims.as_object_mut().unwrap().remove(missing);
            let parts = bearer_parts(&signed_token(Algorithm::EdDSA, &claims));
            assert!(
                matches!(
                    provider.authenticate(&parts).await,
                    Err(ApiError::Unauthorized)
                ),
                "claim obligatorio ausente: {missing}"
            );
        }
        for subject in ["", "\u{0000}"] {
            let mut claims = valid.clone();
            claims["sub"] = serde_json::json!(subject);
            assert!(matches!(
                provider
                    .authenticate(&bearer_parts(&signed_token(Algorithm::EdDSA, &claims)))
                    .await,
                Err(ApiError::Unauthorized)
            ));
        }
        for algorithm in ["RS256", "HS256", "ES256", "none"] {
            parts.headers.insert(
                AUTHORIZATION,
                format!("Bearer {}", token_with_algorithm(&valid_token, algorithm))
                    .parse()
                    .unwrap(),
            );
            assert!(
                matches!(
                    provider.authenticate(&parts).await,
                    Err(ApiError::Unauthorized)
                ),
                "unsupported algorithm accepted: {algorithm}"
            );
        }
    }

    #[tokio::test]
    async fn forwards_only_valid_normalized_profile_claims() {
        let provider = test_provider();
        let jwk: Jwk = serde_json::from_value(ed_jwk("key-1")).unwrap();
        provider
            .cache
            .lock()
            .await
            .keys
            .insert("key-1".into(), DecodingKey::from_jwk(&jwk).unwrap());
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let base = serde_json::json!({"iss":"https://auth.example", "aud":"api", "sub":"account", "iat":now, "exp":now + 300});

        let mut complete = base.clone();
        complete["name"] = serde_json::json!("  Ana García  ");
        complete["email"] = serde_json::json!("  ana@example.com  ");
        let identity = provider
            .authenticate(&bearer_parts(&signed_token(Algorithm::EdDSA, &complete)))
            .await
            .unwrap()
            .unwrap();
        let profile = identity.profile.unwrap();
        assert_eq!(profile.name, "Ana García");
        assert_eq!(profile.email, "ana@example.com");

        for incomplete in [{
            let mut claims = base.clone();
            claims["name"] = serde_json::json!("Ana");
            claims
        }] {
            let identity = provider
                .authenticate(&bearer_parts(&signed_token(Algorithm::EdDSA, &incomplete)))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(identity.profile, None);
        }

        for (name, email) in [
            (" ".to_owned(), "ana@example.com".to_owned()),
            ("Ana".to_owned(), " ".to_owned()),
            ("A".repeat(101), "ana@example.com".to_owned()),
            (
                "Ana\u{0000} García".to_owned(),
                "ana@example.com".to_owned(),
            ),
            ("Ana García".to_owned(), "not-an-email".to_owned()),
        ] {
            let mut invalid = base.clone();
            invalid["name"] = serde_json::json!(name);
            invalid["email"] = serde_json::json!(email);
            assert!(matches!(
                provider
                    .authenticate(&bearer_parts(&signed_token(Algorithm::EdDSA, &invalid)))
                    .await,
                Err(ApiError::Unauthorized)
            ));
        }

        for wrong_type in [serde_json::json!(42), serde_json::json!({"nested": true})] {
            let mut malformed = base.clone();
            malformed["name"] = wrong_type;
            assert!(matches!(
                provider
                    .authenticate(&bearer_parts(&signed_token(Algorithm::EdDSA, &malformed)))
                    .await,
                Err(ApiError::Unauthorized)
            ));
        }
    }

    const RSA_N: &str = "06Gui-57R9emRRhHoLhCcYo1eyotcP89-jN9O_XR7Q_apYI-hrMQIexzXuvpzGxfgysdnO1AaqZALwED_XnEW-MasSRRz8oL2sPA5UpsNDndWw5oWJvRkLwnDRyQzB1YUstz5-588FfUgmro-Wf1nB2RB1e4CErZHF7cQZdEbIMr7hN7A2iBcTjuyx9dLkRyK4QPDBn5FeJa5CtdnrKD78Kyhfl_feBvMYQFRMd63lbX_NVn9g8kkLWxDG-nEhDjM0sfthzOPkmeeazQtbqd46SjrSopGhPFJlu_Db3F7xnj4BgdE8AxbofRdWNpMwKnNvkzSw2o1OIF7QIuKKYFiw";

    fn rsa_jwk(kid: &str) -> serde_json::Value {
        serde_json::json!({"kty":"RSA", "n":RSA_N, "e":"AQAB", "kid":kid, "use":"sig", "alg":"RS256"})
    }

    fn ec_jwk(kid: &str) -> serde_json::Value {
        serde_json::json!({"kty":"EC", "crv":"P-256", "x":"s4hNELlPxarP-eH_e86b2CChmYlxOgk2lwwOynfDPUU", "y":"MzSHc0B7ytqWgzEJpw3t-eaISsxJoPbgFsTCWG3S9u0", "kid":kid, "use":"sig", "alg":"ES256"})
    }

    fn sign(algorithm: JwtAlgorithm, kid: &str, claims: &serde_json::Value) -> String {
        let key = match algorithm {
            JwtAlgorithm::EdDsa => ed_encoding_key(),
            JwtAlgorithm::Rs256 => jsonwebtoken::EncodingKey::from_rsa_pem(include_bytes!(
                "jwt/tests/fixtures/rsa2048-private.pem"
            ))
            .unwrap(),
            JwtAlgorithm::Es256 => jsonwebtoken::EncodingKey::from_ec_pem(include_bytes!(
                "jwt/tests/fixtures/p256-private.pem"
            ))
            .unwrap(),
        };
        let header = jsonwebtoken::Header {
            alg: algorithm.jwt(),
            kid: Some(kid.to_owned()),
            ..Default::default()
        };
        jsonwebtoken::encode(&header, claims, &key).unwrap()
    }

    fn now() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    /// Provider con `jwk` ya en caché, sin red.
    async fn provider_with_key(config: JwtConfig, jwk: serde_json::Value) -> JwtProvider {
        let algorithm = config.algorithm;
        let provider = test_provider_with_config(config);
        let jwk: Jwk = serde_json::from_value(jwk).unwrap();
        let key = validated_decoding_key(&jwk, algorithm).unwrap();
        let kid = jwk.common.key_id.clone().unwrap();
        provider.cache.lock().await.keys.insert(kid, key);
        provider
    }

    async fn verify(provider: &JwtProvider, token: &str) -> Result<Option<AuthIdentity>, ApiError> {
        provider.authenticate(&bearer_parts(token)).await
    }

    #[tokio::test]
    async fn verifies_rs256_and_es256_with_their_own_key_types_only() {
        for (algorithm, jwk) in [
            (JwtAlgorithm::Rs256, rsa_jwk("k")),
            (JwtAlgorithm::Es256, ec_jwk("k")),
        ] {
            let mut cfg = config("https://auth.example/keys");
            cfg.algorithm = algorithm;
            let provider = provider_with_key(cfg, jwk).await;
            let claims = serde_json::json!({"iss":"https://auth.example", "aud":"api", "sub":"account", "iat":now(), "exp":now() + 300});
            let identity = verify(&provider, &sign(algorithm, "k", &claims))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(identity.subject, "account", "{algorithm:?}");

            // Otro algoritmo con el mismo `kid`, aunque la firma sea válida para su clave.
            for other in [
                JwtAlgorithm::EdDsa,
                JwtAlgorithm::Rs256,
                JwtAlgorithm::Es256,
            ] {
                if other != algorithm {
                    assert!(matches!(
                        verify(&provider, &sign(other, "k", &claims)).await,
                        Err(ApiError::Unauthorized)
                    ));
                }
            }
            let valid = sign(algorithm, "k", &claims);
            for forged in ["HS256", "none"] {
                assert!(matches!(
                    verify(&provider, &token_with_algorithm(&valid, forged)).await,
                    Err(ApiError::Unauthorized)
                ));
            }
        }
    }

    #[test]
    fn rsa_and_ec_keys_must_have_the_expected_shape() {
        assert!(accepted(rsa_jwk("r"), JwtAlgorithm::Rs256).unwrap().is_ok());
        assert!(accepted(ec_jwk("e"), JwtAlgorithm::Es256).unwrap().is_ok());

        // RSA de 1024 bits: aplicable pero débil.
        let mut weak = rsa_jwk("r");
        weak["n"] = serde_json::json!(URL_SAFE_NO_PAD.encode([0xC5_u8; 128]));
        assert!(accepted(weak, JwtAlgorithm::Rs256).unwrap().is_err());
        for exponent in ["AQ", "AAEAAQ", "AQAC"] {
            let mut invalid = rsa_jwk("r");
            invalid["e"] = serde_json::json!(exponent);
            assert!(
                accepted(invalid, JwtAlgorithm::Rs256).unwrap().is_err(),
                "{exponent}"
            );
        }
        let mut padded = rsa_jwk("r");
        padded["n"] = serde_json::json!(format!("{RSA_N}="));
        assert!(accepted(padded, JwtAlgorithm::Rs256).unwrap().is_err());

        let mut short = ec_jwk("e");
        short["y"] = serde_json::json!("AQ");
        assert!(accepted(short, JwtAlgorithm::Es256).unwrap().is_err());

        // Otros fines u otros algoritmos del mismo tipo de clave: se ignoran.
        for (field, value) in [
            ("alg", serde_json::json!("RS512")),
            ("alg", serde_json::json!("RSA-OAEP")),
            ("use", serde_json::json!("enc")),
        ] {
            let mut other = rsa_jwk("r");
            other[field] = value;
            assert!(accepted(other, JwtAlgorithm::Rs256).is_none());
        }
        let mut p384 = ec_jwk("e");
        p384["crv"] = serde_json::json!("P-384");
        p384.as_object_mut().unwrap().remove("alg");
        assert!(accepted(p384, JwtAlgorithm::Es256).is_none());
    }

    #[tokio::test]
    async fn jwks_with_keys_for_other_purposes_keeps_the_applicable_ones() {
        let mut encryption = rsa_jwk("enc");
        encryption["use"] = serde_json::json!("enc");
        encryption["alg"] = serde_json::json!("RSA-OAEP");
        let server =
            mock_server(serde_json::json!({"keys":[encryption, ed_jwk("ed"), rsa_jwk("sig")]}))
                .await;
        let mut cfg = config(&server.url);
        cfg.algorithm = JwtAlgorithm::Rs256;
        let provider = JwtProvider::new(cfg).await.unwrap();
        let keys = provider
            .cache
            .lock()
            .await
            .keys
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(keys, ["sig"]);

        let mut cfg = config(&server.url);
        cfg.algorithm = JwtAlgorithm::Es256;
        let error = JwtProvider::new(cfg).await.err().unwrap();
        assert!(
            matches!(error, crate::Error::AuthenticationUnavailable(_)),
            "{error:?}"
        );
        assert!(
            format!("{error:?}").contains("no applicable ES256"),
            "{error:?}"
        );
    }

    #[cfg(feature = "auth-cognito")]
    mod cognito {
        use super::*;

        const POOL: &str = "eu-west-1_AbCdEf123";
        const ISSUER: &str = "https://cognito-idp.eu-west-1.amazonaws.com/eu-west-1_AbCdEf123";

        #[test]
        fn issuer_and_jwks_are_derived_from_the_user_pool() {
            let access = JwtConfig::cognito(POOL, "client1", CognitoTokenUse::Access).unwrap();
            assert_eq!(access.algorithm, JwtAlgorithm::Rs256);
            assert_eq!(access.issuer, ISSUER);
            assert_eq!(access.jwks_url, format!("{ISSUER}/.well-known/jwks.json"));
            assert_eq!(access.audience, Audience::ClientId("client1".into()));
            assert_eq!(
                access.expected_claims,
                [("token_use".into(), "access".into())]
            );
            access.validate().unwrap();

            let id = JwtConfig::cognito(POOL, "client1", CognitoTokenUse::Id).unwrap();
            assert_eq!(id.audience, Audience::Aud("client1".into()));
            assert_eq!(id.expected_claims, [("token_use".into(), "id".into())]);

            assert!(JwtConfig::cognito("us-gov-west-1_abc", "c", CognitoTokenUse::Id).is_ok());
            for pool in [
                "",
                "eu-west-1",
                "_abc",
                "eu_abc",
                "EU-west-1_abc",
                "eu-west-1_",
                "eu-west-1_a/b",
                "evil.com/x_abc",
            ] {
                assert!(
                    JwtConfig::cognito(pool, "client1", CognitoTokenUse::Access).is_err(),
                    "{pool}"
                );
            }
            for client in ["", "a b", "client/1", &"a".repeat(129)] {
                assert!(JwtConfig::cognito(POOL, client, CognitoTokenUse::Access).is_err());
            }
        }

        fn access_claims() -> serde_json::Value {
            serde_json::json!({"iss":ISSUER, "sub":"5f1c-uuid", "client_id":"client1", "token_use":"access", "scope":"aws.cognito.signin.user.admin", "iat":now(), "exp":now() + 300})
        }

        async fn cognito_provider(token_use: CognitoTokenUse) -> JwtProvider {
            let config = JwtConfig::cognito(POOL, "client1", token_use).unwrap();
            provider_with_key(config, rsa_jwk("cognito")).await
        }

        #[tokio::test]
        async fn access_tokens_check_client_id_and_token_use() {
            let provider = cognito_provider(CognitoTokenUse::Access).await;
            let identity = verify(
                &provider,
                &sign(JwtAlgorithm::Rs256, "cognito", &access_claims()),
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(
                (identity.issuer.as_str(), identity.subject.as_str()),
                (ISSUER, "5f1c-uuid")
            );
            assert_eq!(
                identity.profile, None,
                "los access tokens no traen perfil por defecto"
            );

            let mut with_profile = access_claims();
            with_profile["name"] = serde_json::json!(" Ana ");
            with_profile["email"] = serde_json::json!("ana@example.com");
            let identity = verify(
                &provider,
                &sign(JwtAlgorithm::Rs256, "cognito", &with_profile),
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(identity.profile.unwrap().name, "Ana");

            for (field, value) in [
                ("client_id", Some(serde_json::json!("other"))),
                ("client_id", Some(serde_json::json!(["client1"]))),
                ("client_id", None),
                ("token_use", Some(serde_json::json!("id"))),
                ("token_use", None),
                (
                    "iss",
                    Some(serde_json::json!(
                        "https://cognito-idp.eu-west-1.amazonaws.com/eu-west-1_Other"
                    )),
                ),
            ] {
                let mut claims = access_claims();
                match value {
                    Some(value) => claims[field] = value,
                    None => {
                        claims.as_object_mut().unwrap().remove(field);
                    }
                }
                assert!(
                    matches!(
                        verify(&provider, &sign(JwtAlgorithm::Rs256, "cognito", &claims)).await,
                        Err(ApiError::Unauthorized)
                    ),
                    "{field}"
                );
            }
        }

        #[tokio::test]
        async fn id_tokens_check_aud_and_token_use() {
            let provider = cognito_provider(CognitoTokenUse::Id).await;
            let id = serde_json::json!({"iss":ISSUER, "sub":"5f1c-uuid", "aud":"client1", "token_use":"id", "email":"ana@example.com", "name":"Ana", "iat":now(), "exp":now() + 300});
            let identity = verify(&provider, &sign(JwtAlgorithm::Rs256, "cognito", &id))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(identity.profile.unwrap().email, "ana@example.com");

            // Un access token no sirve donde se esperan ID tokens, ni al revés.
            assert!(matches!(
                verify(
                    &provider,
                    &sign(JwtAlgorithm::Rs256, "cognito", &access_claims())
                )
                .await,
                Err(ApiError::Unauthorized)
            ));
            let access = cognito_provider(CognitoTokenUse::Access).await;
            assert!(matches!(
                verify(&access, &sign(JwtAlgorithm::Rs256, "cognito", &id)).await,
                Err(ApiError::Unauthorized)
            ));
            for (field, value) in [("aud", "other"), ("token_use", "access")] {
                let mut claims = id.clone();
                claims[field] = serde_json::json!(value);
                assert!(matches!(
                    verify(&provider, &sign(JwtAlgorithm::Rs256, "cognito", &claims)).await,
                    Err(ApiError::Unauthorized)
                ));
            }
        }
    }

    #[test]
    fn algorithm_names_are_exact_and_profile_claims_configurable() {
        assert_eq!(
            "RS256".parse::<JwtAlgorithm>().unwrap(),
            JwtAlgorithm::Rs256
        );
        assert_eq!(
            "EdDSA".parse::<JwtAlgorithm>().unwrap(),
            JwtAlgorithm::EdDsa
        );
        for invalid in ["rs256", "HS256", "none", "RS512", " ES256"] {
            assert!(invalid.parse::<JwtAlgorithm>().is_err(), "{invalid}");
        }
        let mut cfg = config("https://auth.example/keys");
        cfg.profile_claims.name = String::new();
        assert!(cfg.validate().is_err());
        let mut cfg = config("https://auth.example/keys");
        cfg.expected_claims = vec![("token_use".into(), " ".into())];
        assert!(cfg.validate().is_err());
    }

    #[tokio::test]
    async fn profile_claim_names_come_from_the_configuration() {
        let mut cfg = config("https://auth.example/keys");
        cfg.profile_claims.name = "nickname".into();
        let provider = provider_with_key(cfg, ed_jwk("key-1")).await;
        let claims = serde_json::json!({"iss":"https://auth.example", "aud":"api", "sub":"account", "iat":now(), "exp":now() + 300, "name":"Ignorado", "nickname":"Ana", "email":"ana@example.com"});
        let profile = verify(&provider, &sign(JwtAlgorithm::EdDsa, "key-1", &claims))
            .await
            .unwrap()
            .unwrap()
            .profile
            .unwrap();
        assert_eq!(profile.name, "Ana");
    }

    /// Access tokens OAuth del recurso MCP (RFC 9068): los mismos emisor y claves que la
    /// API, pero otra audiencia y otro tipo de token.
    #[cfg(feature = "mcp")]
    mod resource_tokens {
        use super::*;

        const RESOURCE: &str = "https://api.example/mcp";

        fn token(typ: Option<&str>, claims: &serde_json::Value) -> String {
            let header = jsonwebtoken::Header {
                alg: Algorithm::EdDSA,
                kid: Some("key-1".into()),
                typ: typ.map(Into::into),
                ..Default::default()
            };
            jsonwebtoken::encode(&header, claims, &ed_encoding_key()).unwrap()
        }

        async fn provider() -> JwtProvider {
            let provider = test_provider();
            let jwk: Jwk = serde_json::from_value(ed_jwk("key-1")).unwrap();
            let key = DecodingKey::from_jwk(&jwk).unwrap();
            provider.cache.lock().await.keys.insert("key-1".into(), key);
            provider
        }

        fn access(extra: serde_json::Value) -> serde_json::Value {
            let now = now();
            let mut claims = serde_json::json!({
                "iss": "https://auth.example", "aud": RESOURCE, "sub": "user-1",
                "client_id": "https://client.example/metadata.json",
                "scope": "openid mcp:read", "iat": now, "exp": now + 300,
            });
            claims
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            claims
        }

        #[tokio::test]
        async fn accepts_access_tokens_for_the_resource_with_their_scopes() {
            let verifier = provider().await.resource_verifier(RESOURCE);
            for typ in ["at+jwt", "application/at+jwt", "AT+JWT"] {
                let verified = verifier
                    .verify(&token(Some(typ), &access(serde_json::json!({}))))
                    .await
                    .unwrap();
                assert_eq!(verified.identity.issuer, "https://auth.example");
                assert_eq!(verified.identity.subject, "user-1");
                assert_eq!(verified.scopes, ["openid", "mcp:read"]);
            }
            // `aud` como lista (Better Auth añade userinfo con el scope openid).
            let listed =
                access(serde_json::json!({"aud": [RESOURCE, "https://auth.example/userinfo"]}));
            assert!(
                verifier
                    .verify(&token(Some("at+jwt"), &listed))
                    .await
                    .is_ok()
            );
            let unscoped = access(serde_json::json!({"scope": null}));
            let mut unscoped = unscoped.as_object().unwrap().clone();
            unscoped.remove("scope");
            let verified = verifier
                .verify(&token(Some("at+jwt"), &serde_json::Value::Object(unscoped)))
                .await
                .unwrap();
            assert!(verified.scopes.is_empty());
        }

        #[tokio::test]
        async fn rejects_tokens_for_other_audiences_types_or_without_a_user() {
            let verifier = provider().await.resource_verifier(RESOURCE);
            let rejected = [
                // JWT de sesión de la API: otra audiencia y sin `typ` de access token.
                (None, access(serde_json::json!({"aud": "api"}))),
                (Some("at+jwt"), access(serde_json::json!({"aud": "api"}))),
                (
                    Some("at+jwt"),
                    access(serde_json::json!({"aud": "https://api.example/mcp/"})),
                ),
                (
                    Some("at+jwt"),
                    access(serde_json::json!({"aud": "https://other.example/mcp"})),
                ),
                // Un ID token o un JWT genérico con la audiencia correcta.
                (None, access(serde_json::json!({}))),
                (Some("JWT"), access(serde_json::json!({}))),
                // `client_credentials`: el cliente es el `sub`.
                (
                    Some("at+jwt"),
                    access(serde_json::json!({"client_id": "user-1"})),
                ),
                (Some("at+jwt"), access(serde_json::json!({"client_id": 7}))),
                (
                    Some("at+jwt"),
                    access(serde_json::json!({"scope": ["mcp:read"]})),
                ),
                (
                    Some("at+jwt"),
                    access(serde_json::json!({"iss": "https://other.example"})),
                ),
                (
                    Some("at+jwt"),
                    access(serde_json::json!({"exp": now() - 60})),
                ),
            ];
            for (typ, claims) in rejected {
                assert!(
                    matches!(
                        verifier.verify(&token(typ, &claims)).await,
                        Err(ApiError::Unauthorized)
                    ),
                    "{typ:?} {claims}"
                );
            }
        }

        #[tokio::test]
        async fn the_api_rejects_access_tokens_issued_for_the_resource() {
            let provider = provider().await;
            let mut parts = axum::http::Request::new(()).into_parts().0;
            let mcp_token = token(Some("at+jwt"), &access(serde_json::json!({})));
            parts.headers.insert(
                AUTHORIZATION,
                format!("Bearer {mcp_token}").parse().unwrap(),
            );
            assert!(matches!(
                provider.authenticate(&parts).await,
                Err(ApiError::Unauthorized)
            ));
        }
    }
}
