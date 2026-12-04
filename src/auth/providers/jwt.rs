//! JWT verifier with public keys from a JWKS (feature `auth-jwt`).
//!
//! A single algorithm, fixed by configuration ([`JwtAlgorithm`]): it is never read from the
//! token and no alternatives are tried. `none` and symmetric algorithms (HS*) do not exist here.
//! Presets: [`JwtConfig::better_auth`] (EdDSA) and [`JwtConfig::cognito`] (RS256). See
//! [`guides::authentication`](crate::guides::authentication).

use std::{
    collections::HashMap,
    net::IpAddr,
    str::FromStr,
    sync::{Arc, PoisonError, RwLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use crate::error::{ConfigError, ensure_config};
use axum::http::request::Parts;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use jsonwebtoken::{
    Algorithm, DecodingKey, Header, Validation, decode, decode_header,
    jwk::{AlgorithmParameters, EllipticCurve, Jwk},
};
use serde_json::{Map, Value};
use tokio::{
    sync::{Mutex, MutexGuard},
    // Tokio's clock, so that tests can pause it; the same as `std` otherwise.
    time::Instant,
};

use super::super::{AuthIdentity, AuthProfile, AuthenticationProvider, bearer_token};
use crate::http::ApiError;

const MAX_JWKS_BYTES: usize = 256 * 1024;
const MAX_JWKS_KEYS: usize = 64;
const MAX_CONFIG_VALUE_BYTES: usize = 2048;
const MIN_RSA_BITS: usize = 2048;
const MAX_RSA_BITS: usize = 8192;
const UNKNOWN_KID_REFRESH_COOLDOWN: Duration = Duration::from_secs(30);
const CLOCK_LEEWAY_SECONDS: u64 = 30;
/// Default for [`JwtConfig::max_stale`].
pub const DEFAULT_MAX_STALE: Duration = Duration::from_secs(3600);
const MAX_STALE_LIMIT: Duration = Duration::from_secs(86_400);

/// Accepted signature algorithm. Each one requires its own key type in the JWKS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum JwtAlgorithm {
    /// `EdDSA` with OKP/Ed25519 keys (Better Auth).
    EdDsa,
    /// `RS256` with 2048- to 8192-bit RSA keys (Cognito, Auth0, Keycloak, Entra ID…).
    Rs256,
    /// `ES256` with EC P-256 keys.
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

    /// Name in `alg` and in `AUTH_JWT_ALGORITHM`.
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

    /// Exact name: `EdDSA`, `RS256` or `ES256`.
    fn from_str(value: &str) -> Result<Self, ConfigError> {
        [Self::EdDsa, Self::Rs256, Self::Es256]
            .into_iter()
            .find(|algorithm| algorithm.name() == value)
            .ok_or_else(|| {
                ConfigError::of(
                    "AUTH_JWT_ALGORITHM",
                    "AUTH_JWT_ALGORITHM must be EdDSA, RS256 or ES256",
                )
            })
    }
}

/// Claim that identifies the application the token is intended for.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Audience {
    /// `aud` must contain this value (standard; Cognito ID tokens).
    Aud(String),
    /// `client_id` must be exactly this value; `aud` is not checked. For issuers whose
    /// access tokens carry no `aud`, such as Cognito.
    ClientId(String),
}

impl Audience {
    fn value(&self) -> &str {
        match self {
            Self::Aud(value) | Self::ClientId(value) => value,
        }
    }
}

/// Names of the optional profile claims ([`AuthProfile`]).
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

/// Cognito token type accepted by the API; see [`JwtConfig::cognito`].
#[cfg(feature = "auth-cognito")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CognitoTokenUse {
    /// Access token (`token_use=access`, `client_id`): the one AWS recommends for APIs. It
    /// carries no `name` or `email` unless a *pre token generation* trigger adds them.
    Access,
    /// ID token (`token_use=id`, `aud`): includes the user's attributes.
    Id,
}

/// Verifier configuration. It is validated without network access.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct JwtConfig {
    pub algorithm: JwtAlgorithm,
    /// Exact value of `iss`.
    pub issuer: String,
    pub audience: Audience,
    /// HTTPS, except HTTP to loopback for development. URLs from the token are never used.
    pub jwks_url: String,
    pub profile_claims: ProfileClaims,
    /// String claims that must have exactly that value (e.g. `token_use`).
    pub expected_claims: Vec<(String, String)>,
    /// Lifetime of cached keys: 5–3600 s.
    pub cache_ttl: Duration,
    /// How long an expired key is still accepted while the JWKS cannot be refreshed: 0–86400
    /// s. Zero rejects expired keys (`503` while the issuer is down).
    pub max_stale: Duration,
    /// Maximum time for each JWKS download: up to 60 s.
    pub request_timeout: Duration,
}

impl JwtConfig {
    /// Configuration with a `name`/`email` profile, a 300 s cache, expired keys accepted for
    /// up to 1 h if the JWKS does not answer, and a 5 s download timeout.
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
            max_stale: DEFAULT_MAX_STALE,
            request_timeout: Duration::from_secs(5),
        }
    }

    /// Better Auth (JWT plugin): EdDSA/Ed25519 and `aud`.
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

    /// Amazon Cognito: RS256, issuer and JWKS derived from the user pool, client checked in
    /// `client_id` (access) or `aud` (ID), and exact `token_use`.
    ///
    /// `user_pool_id` has the form `<region>_<id>`, e.g. `eu-west-1_AbCdEf123`.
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
                    "AUTH_COGNITO_USER_POOL_ID must have the form <region>_<id>",
                )
            })?;
        ensure_config!(
            !client_id.is_empty()
                && client_id.len() <= 128
                && client_id.bytes().all(|b| b.is_ascii_alphanumeric()),
            "AUTH_COGNITO_CLIENT_ID",
            "AUTH_COGNITO_CLIENT_ID is not valid"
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
            "AUTH_ISSUER is not valid"
        );
        ensure_config!(
            bounded(self.audience.value()),
            "AUTH_AUDIENCE",
            "the JWT audience is not valid"
        );
        let claim_name = |name: &str| !name.is_empty() && name.len() <= 256;
        if !(claim_name(&self.profile_claims.name) && claim_name(&self.profile_claims.email)) {
            return Err(ConfigError::new("profile claims must have a name"));
        };
        if !(self
            .expected_claims
            .iter()
            .all(|(name, value)| claim_name(name) && bounded(value)))
        {
            return Err(ConfigError::new(
                "expected claims must have a name and a value",
            ));
        };
        ensure_config!(
            self.cache_ttl >= Duration::from_secs(5) && self.cache_ttl <= Duration::from_secs(3600),
            "AUTH_JWKS_CACHE_SECONDS",
            "AUTH_JWKS_CACHE_SECONDS must be between 5 and 3600"
        );
        ensure_config!(
            self.max_stale <= MAX_STALE_LIMIT,
            "AUTH_JWKS_MAX_STALE_SECONDS",
            "AUTH_JWKS_MAX_STALE_SECONDS must be between 0 and 86400"
        );
        ensure_config!(
            !self.request_timeout.is_zero() && self.request_timeout <= Duration::from_secs(60),
            "AUTH_HTTP_TIMEOUT_SECONDS",
            "AUTH_HTTP_TIMEOUT_SECONDS must be between 1 and 60"
        );

        let url = reqwest::Url::parse(&self.jwks_url)
            .map_err(|_| ConfigError::of("AUTH_JWKS_URL", "AUTH_JWKS_URL is not valid"))?;
        ensure_config!(
            url.username().is_empty() && url.password().is_none(),
            "AUTH_JWKS_URL",
            "AUTH_JWKS_URL must not contain credentials"
        );
        ensure_config!(
            url.query().is_none() && url.fragment().is_none(),
            "AUTH_JWKS_URL",
            "AUTH_JWKS_URL must not contain a query or fragment"
        );
        let local_http =
            url.scheme() == "http" && is_loopback_host(url.host_str().unwrap_or_default());
        ensure_config!(
            url.scheme() == "https" || local_http,
            "AUTH_JWKS_URL",
            "AUTH_JWKS_URL must use HTTPS, except HTTP to loopback"
        );
        ensure_config!(
            url.host_str().is_some(),
            "AUTH_JWKS_URL",
            "AUTH_JWKS_URL must have a host"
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

/// Provider that verifies `Authorization: Bearer` with [`JwtConfig`].
///
/// [`JwtProvider::new`] downloads the JWKS: an unreachable issuer stops startup. After that:
///
/// - Keys are refreshed when the cache expires or when a token carries an unknown `kid` (at
///   most once every 30 s), with a single download at a time.
/// - An expired key is still accepted for [`JwtConfig::max_stale`] while the refresh fails or
///   is in progress, so a JWKS outage does not take authentication down. A key that a
///   successful refresh no longer publishes is rejected immediately.
/// - [`JwtProvider::spawn_key_refresh`] refreshes ahead of expiry in a background task, so no
///   request waits for the download. [`crate::run`] starts it with the HTTP runtime, not in
///   Lambda, where the process is frozen between invocations.
#[derive(Clone)]
pub struct JwtProvider {
    config: JwtConfig,
    validation: Validation,
    keys: Arc<KeySet>,
}

/// JWKS source and key cache shared by every clone of the provider.
struct KeySet {
    client: reqwest::Client,
    url: String,
    algorithm: JwtAlgorithm,
    ttl: Duration,
    max_stale: Duration,
    /// Never held across an `.await`.
    cache: RwLock<KeyCache>,
    /// Single-flight guard for downloads.
    refresh: Mutex<()>,
}

struct KeyCache {
    keys: HashMap<String, DecodingKey>,
    /// Last successful download.
    fetched_at: Instant,
    last_unknown_refresh: Instant,
    /// Last failed (or interrupted) download; cleared by a successful one.
    failed_refresh_at: Option<Instant>,
}

/// Result of looking a `kid` up in the cache without touching the network.
enum Lookup {
    Fresh(DecodingKey),
    /// Expired but within `max_stale`. `backoff` means a refresh failed less than the
    /// cooldown ago and must not be retried yet.
    Stale {
        key: DecodingKey,
        backoff: bool,
    },
    /// Unknown `kid` in a fresh cache that was refreshed less than the cooldown ago.
    Rejected,
    /// The key can only come from a new download.
    Refresh,
}

impl KeySet {
    fn read(&self) -> std::sync::RwLockReadGuard<'_, KeyCache> {
        self.cache.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, KeyCache> {
        self.cache.write().unwrap_or_else(PoisonError::into_inner)
    }

    fn lookup(&self, kid: &str) -> Lookup {
        let cache = self.read();
        let age = cache.fetched_at.elapsed();
        let key = cache.keys.get(kid).cloned();
        if age < self.ttl {
            return match key {
                Some(key) => Lookup::Fresh(key),
                None if cache.last_unknown_refresh.elapsed() < UNKNOWN_KID_REFRESH_COOLDOWN => {
                    Lookup::Rejected
                }
                None => Lookup::Refresh,
            };
        }
        match key {
            Some(key) if age < self.ttl.saturating_add(self.max_stale) => Lookup::Stale {
                key,
                backoff: cache
                    .failed_refresh_at
                    .is_some_and(|failed| failed.elapsed() < UNKNOWN_KID_REFRESH_COOLDOWN),
            },
            _ => Lookup::Refresh,
        }
    }

    /// Key published by the last successful download.
    fn current(&self, kid: &str) -> Option<DecodingKey> {
        self.read().keys.get(kid).cloned()
    }

    /// Downloads the JWKS and replaces the cache. The caller holds `refresh`.
    async fn refresh(&self, _single_flight: &MutexGuard<'_, ()>) -> Result<(), ()> {
        // Mark the attempt as failed before the I/O: if the request that runs it is cancelled,
        // the backoff still applies. Only a completed download clears it.
        self.write().failed_refresh_at = Some(Instant::now());
        match fetch_keys(&self.client, &self.url, self.algorithm).await {
            Ok(keys) => {
                let now = Instant::now();
                let mut cache = self.write();
                cache.keys = keys;
                cache.fetched_at = now;
                cache.last_unknown_refresh = now;
                cache.failed_refresh_at = None;
                Ok(())
            }
            Err(error) => {
                tracing::warn!(
                    error = crate::error::describe(&error),
                    "Could not refresh the JWKS"
                );
                self.write().failed_refresh_at = Some(Instant::now());
                Err(())
            }
        }
    }

    /// When the background task should refresh next: after the cooldown if the last attempt
    /// failed, otherwise at 80 % of the cache lifetime.
    fn next_refresh(&self) -> Instant {
        let cache = self.read();
        match cache.failed_refresh_at {
            Some(failed) => failed + UNKNOWN_KID_REFRESH_COOLDOWN,
            None => cache.fetched_at + self.ttl.mul_f64(0.8),
        }
    }
}

impl JwtProvider {
    /// Validates the configuration ([`crate::Error::Configuration`]) and downloads the JWKS
    /// ([`crate::Error::AuthenticationUnavailable`] if it does not answer or has no usable
    /// keys).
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
            keys: Arc::new(KeySet {
                client,
                url: config.jwks_url.clone(),
                algorithm: config.algorithm,
                ttl: config.cache_ttl,
                max_stale: config.max_stale,
                cache: RwLock::new(KeyCache {
                    keys,
                    fetched_at: now,
                    // Permit an immediate refresh for a genuinely rotated key after startup.
                    last_unknown_refresh: now
                        .checked_sub(UNKNOWN_KID_REFRESH_COOLDOWN)
                        .unwrap_or(now),
                    failed_refresh_at: None,
                }),
                refresh: Mutex::new(()),
            }),
            config,
        })
    }

    /// Starts a Tokio task that refreshes the keys before the cache expires (and retries every
    /// 30 s while the issuer fails), so requests never wait for the download. It ends when the
    /// last clone of the provider is dropped.
    ///
    /// For long-lived processes such as the HTTP server; [`crate::run`] calls it for
    /// `.auth()`. Do not use it in Lambda: the process is frozen between invocations and the
    /// refresh happens during a request anyway. Must be called inside a Tokio runtime.
    pub fn spawn_key_refresh(&self) {
        let keys = Arc::downgrade(&self.keys);
        tokio::spawn(async move {
            loop {
                let Some(next) = keys.upgrade().map(|keys| keys.next_refresh()) else {
                    return;
                };
                tokio::time::sleep_until(next).await;
                let Some(keys) = keys.upgrade() else {
                    return;
                };
                // Wait for a refresh already in progress instead of starting another one, then
                // check again: it may have made this one unnecessary.
                let guard = keys.refresh.lock().await;
                if keys.next_refresh() <= Instant::now() {
                    let _ = keys.refresh(&guard).await;
                }
            }
        });
    }

    async fn key_for(&self, kid: &str) -> Result<DecodingKey, ApiError> {
        match self.keys.lookup(kid) {
            Lookup::Fresh(key) => return Ok(key),
            Lookup::Rejected => return Err(ApiError::Unauthorized),
            Lookup::Stale { key, backoff } => {
                // An expired key never makes a request wait for another one's download, nor
                // retries a failing issuer before the cooldown.
                if backoff {
                    return Ok(key);
                }
                let Ok(guard) = self.keys.refresh.try_lock() else {
                    return Ok(key);
                };
                return match self.keys.refresh(&guard).await {
                    // A key the issuer no longer publishes has been withdrawn.
                    Ok(()) => self.keys.current(kid).ok_or(ApiError::Unauthorized),
                    Err(()) => Ok(key),
                };
            }
            Lookup::Refresh => {}
        }

        let guard = self.keys.refresh.lock().await;
        // Another request may have refreshed while this one waited.
        match self.keys.lookup(kid) {
            Lookup::Fresh(key) | Lookup::Stale { key, .. } => return Ok(key),
            Lookup::Rejected => return Err(ApiError::Unauthorized),
            Lookup::Refresh => {}
        }
        {
            let mut cache = self.keys.write();
            if cache.fetched_at.elapsed() < self.keys.ttl {
                // Unknown `kid` with fresh keys: counts towards the cooldown.
                cache.last_unknown_refresh = Instant::now();
            } else if cache
                .failed_refresh_at
                .is_some_and(|failed| failed.elapsed() < UNKNOWN_KID_REFRESH_COOLDOWN)
            {
                return Err(ApiError::AuthenticationUnavailable);
            }
        }
        match self.keys.refresh(&guard).await {
            Ok(()) => self.keys.current(kid).ok_or(ApiError::Unauthorized),
            Err(()) => Err(ApiError::AuthenticationUnavailable),
        }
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
    /// Header and claims of a token signed with the configured algorithm and keys and
    /// valid according to `validation` (`exp`, `nbf`, `iss`, `aud`).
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

    /// Verifier for OAuth access tokens issued for `resource` (RFC 8707/9068), with the
    /// same issuer, algorithm and key cache as this provider. Used by the MCP server.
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

    /// The exact issuer that signs the tokens.
    #[cfg(feature = "mcp")]
    pub(crate) fn issuer(&self) -> &str {
        &self.config.issuer
    }

    /// Identity from claims already verified for signature, `exp`, `nbf`, `iss` and `aud`.
    ///
    /// `check_client` applies [`Audience::ClientId`]; an access token for another resource is
    /// issued to the OAuth client that requested it, so it is not checked there.
    fn identity(&self, claims: &Map<String, Value>, check_client: bool) -> Option<AuthIdentity> {
        // Absent → `None`; present with another type → token rejected.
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

/// Verifier for a resource's access tokens; see [`JwtProvider::resource_verifier`].
#[cfg(feature = "mcp")]
#[derive(Clone)]
pub(crate) struct ResourceVerifier {
    provider: JwtProvider,
    validation: Validation,
}

#[cfg(feature = "mcp")]
impl ResourceVerifier {
    /// Requires, in addition to signature, issuer and expiry: `aud` with the resource, a
    /// `typ: at+jwt` header (RFC 9068, so that ID tokens and session JWTs are not accepted)
    /// and a user as `sub`. A `client_credentials` token carries the client as `sub` (RFC 9068
    /// §2.2): it represents no user and is rejected.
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
        // `client_id` is checked in `identity`.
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

/// Whether the key can verify `algorithm`. Others (another type, curve or `alg`, encryption
/// use) are ignored: a JWKS may publish keys for other purposes. An applicable but malformed
/// or weak key fails the whole download.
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

/// Base64url without padding and in canonical form.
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
        cfg.request_timeout = Duration::from_secs(5);
        cfg.max_stale = Duration::from_secs(86_401);
        assert!(cfg.validate().is_err());
        cfg.max_stale = Duration::ZERO;
        assert!(cfg.validate().is_ok());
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
            .keys
            .cache
            .write()
            .unwrap()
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

    /// Key accepted for `algorithm`, or the reason for rejection (`None`: ignored).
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
        // Keys for other purposes: ignored without invalidating the rest of the JWKS.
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
        // Malformed applicable keys: error.
        for x in ["AQ", "pu6f8SrPGnFHhQgfOGTN33idLdGpw7oMXynAisjZQKU="] {
            let mut invalid = valid.clone();
            invalid["x"] = serde_json::json!(x);
            assert!(accepted(invalid, JwtAlgorithm::EdDsa).unwrap().is_err());
        }
        assert!(accepted(serde_json::json!({"kty":"RSA"}), JwtAlgorithm::EdDsa).is_none());
        assert!(accepted(serde_json::json!({"kty":"oct"}), JwtAlgorithm::EdDsa).is_none());
        // The Ed25519 key is not valid for the other algorithms.
        assert!(accepted(valid.clone(), JwtAlgorithm::Rs256).is_none());
        assert!(accepted(valid, JwtAlgorithm::Es256).is_none());
    }

    /// Makes the cache look downloaded `age` ago.
    fn age_cache(provider: &JwtProvider, age: Duration) {
        provider.keys.cache.write().unwrap().fetched_at = Instant::now() - age;
    }

    #[tokio::test]
    async fn failed_expiry_refresh_serves_the_stale_key_and_is_cooled_down() {
        let server = mock_server(fixture_jwks("key-1")).await;
        let provider = JwtProvider::new(config(&server.url)).await.unwrap();
        age_cache(&provider, Duration::from_secs(61));
        *server.state.status.write().unwrap() = StatusCode::SERVICE_UNAVAILABLE;
        let parts = bearer_parts(&fixture_token("key-1", None));

        // The issuer is down: the expired key keeps authenticating.
        assert!(provider.authenticate(&parts).await.is_ok());
        assert_eq!(server.state.requests.load(Ordering::SeqCst), 2);
        // Within the cooldown it does not retry the download.
        assert!(provider.authenticate(&parts).await.is_ok());
        assert_eq!(server.state.requests.load(Ordering::SeqCst), 2);

        *server.state.status.write().unwrap() = StatusCode::OK;
        provider.keys.cache.write().unwrap().failed_refresh_at =
            Some(Instant::now() - UNKNOWN_KID_REFRESH_COOLDOWN);
        assert!(provider.authenticate(&parts).await.is_ok());
        assert_eq!(server.state.requests.load(Ordering::SeqCst), 3);
        assert!(matches!(provider.keys.lookup("key-1"), Lookup::Fresh(_)));
    }

    #[tokio::test]
    async fn keys_older_than_max_stale_are_not_used() {
        let server = mock_server(fixture_jwks("key-1")).await;
        let mut cfg = config(&server.url);
        cfg.max_stale = Duration::from_secs(120);
        let provider = JwtProvider::new(cfg).await.unwrap();
        *server.state.status.write().unwrap() = StatusCode::SERVICE_UNAVAILABLE;
        let parts = bearer_parts(&fixture_token("key-1", None));

        age_cache(&provider, Duration::from_secs(60 + 121));
        assert!(matches!(
            provider.authenticate(&parts).await,
            Err(ApiError::AuthenticationUnavailable)
        ));
        assert!(matches!(
            provider.authenticate(&parts).await,
            Err(ApiError::AuthenticationUnavailable)
        ));
        assert_eq!(server.state.requests.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn zero_max_stale_never_uses_an_expired_key() {
        let server = mock_server(fixture_jwks("key-1")).await;
        let mut cfg = config(&server.url);
        cfg.max_stale = Duration::ZERO;
        let provider = JwtProvider::new(cfg).await.unwrap();
        age_cache(&provider, Duration::from_secs(61));
        *server.state.status.write().unwrap() = StatusCode::SERVICE_UNAVAILABLE;
        assert!(matches!(
            provider
                .authenticate(&bearer_parts(&fixture_token("key-1", None)))
                .await,
            Err(ApiError::AuthenticationUnavailable)
        ));
    }

    #[tokio::test]
    async fn a_key_withdrawn_by_a_successful_refresh_is_rejected_at_once() {
        let server = mock_server(fixture_jwks("key-1")).await;
        let provider = JwtProvider::new(config(&server.url)).await.unwrap();
        age_cache(&provider, Duration::from_secs(61));
        *server.state.body.write().unwrap() = serde_json::to_vec(&fixture_jwks("key-2")).unwrap();
        assert!(matches!(
            provider
                .authenticate(&bearer_parts(&fixture_token("key-1", None)))
                .await,
            Err(ApiError::Unauthorized)
        ));
        assert!(
            provider
                .authenticate(&bearer_parts(&fixture_token("key-2", None)))
                .await
                .is_ok()
        );
        assert_eq!(server.state.requests.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn requests_do_not_wait_for_a_refresh_in_progress_while_the_key_is_stale() {
        let server = mock_server(fixture_jwks("key-1")).await;
        let provider = JwtProvider::new(config(&server.url)).await.unwrap();
        age_cache(&provider, Duration::from_secs(61));
        server.state.stall.store(true, Ordering::SeqCst);
        let token = fixture_token("key-1", None);
        let refreshing = provider.clone();
        let parts = bearer_parts(&token);
        let first = tokio::spawn(async move { refreshing.authenticate(&parts).await });
        server.state.started.notified().await;

        let result = tokio::time::timeout(
            Duration::from_millis(250),
            provider.authenticate(&bearer_parts(&token)),
        )
        .await;
        assert!(result.is_ok_and(|result| result.is_ok()));
        server.state.release.notify_one();
        assert!(first.await.unwrap().is_ok());
        assert_eq!(server.state.requests.load(Ordering::SeqCst), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn background_refresh_renews_keys_before_they_expire_and_stops_with_the_provider() {
        let server = mock_server(fixture_jwks("key-1")).await;
        let provider = JwtProvider::new(config(&server.url)).await.unwrap();
        let requests = || server.state.requests.load(Ordering::SeqCst);
        let failed = || provider.keys.read().failed_refresh_at.is_some();
        provider.spawn_key_refresh();

        // At 80 % of the 60 s lifetime, before any request finds the cache expired.
        tokio::time::sleep(Duration::from_secs(47)).await;
        assert_eq!(requests(), 1);
        tokio::time::sleep(Duration::from_secs(2)).await;
        wait_until(|| requests() == 2 && !failed()).await;
        assert!(matches!(provider.keys.lookup("key-1"), Lookup::Fresh(_)));

        // Failures are retried after the cooldown, not in a loop.
        *server.state.status.write().unwrap() = StatusCode::SERVICE_UNAVAILABLE;
        tokio::time::sleep(Duration::from_secs(49)).await;
        wait_until(|| requests() == 3 && failed()).await;
        tokio::time::sleep(Duration::from_secs(20)).await;
        assert_eq!(requests(), 3);
        tokio::time::sleep(Duration::from_secs(15)).await;
        wait_until(|| requests() == 4).await;

        // The task does not keep the provider alive.
        drop(provider);
        *server.state.status.write().unwrap() = StatusCode::OK;
        tokio::time::sleep(Duration::from_secs(600)).await;
        assert_eq!(requests(), 4);
    }

    /// Lets real socket I/O progress while the clock is paused: yielding keeps the runtime busy,
    /// so it does not jump to the next timer (such as the download timeout).
    async fn wait_until(condition: impl Fn() -> bool) {
        for _ in 0..2000 {
            if condition() {
                return;
            }
            tokio::task::yield_now().await;
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("condition not reached");
    }

    #[tokio::test]
    async fn concurrent_expiry_refresh_is_singleflight() {
        let server = mock_server(fixture_jwks("key-1")).await;
        let provider = JwtProvider::new(config(&server.url)).await.unwrap();
        age_cache(&provider, Duration::from_secs(61));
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
    async fn cancelled_refresh_keeps_backoff_and_serves_the_stale_key() {
        let server = mock_server(fixture_jwks("key-1")).await;
        let provider = JwtProvider::new(config(&server.url)).await.unwrap();
        age_cache(&provider, Duration::from_secs(61));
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
        assert!(result.is_ok_and(|result| result.is_ok()));
        assert_eq!(server.state.requests.load(Ordering::SeqCst), 2);
        server.state.release.notify_one();
    }

    #[tokio::test]
    async fn cancelled_refresh_keeps_backoff_once_keys_are_too_old() {
        let server = mock_server(fixture_jwks("key-1")).await;
        let mut cfg = config(&server.url);
        cfg.max_stale = Duration::ZERO;
        let provider = JwtProvider::new(cfg).await.unwrap();
        age_cache(&provider, Duration::from_secs(61));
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
            validation: validation(&config),
            keys: Arc::new(KeySet {
                client: reqwest::Client::new(),
                url: config.jwks_url.clone(),
                algorithm: config.algorithm,
                ttl: config.cache_ttl,
                max_stale: config.max_stale,
                cache: std::sync::RwLock::new(KeyCache {
                    keys: HashMap::new(),
                    fetched_at: Instant::now(),
                    last_unknown_refresh: Instant::now(),
                    failed_refresh_at: None,
                }),
                refresh: Mutex::new(()),
            }),
            config,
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
        provider
            .keys
            .cache
            .write()
            .unwrap()
            .keys
            .insert("key-1".into(), key);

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
                "required claim missing: {missing}"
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
            .keys
            .cache
            .write()
            .unwrap()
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

    /// Provider with `jwk` already cached, without network.
    async fn provider_with_key(config: JwtConfig, jwk: serde_json::Value) -> JwtProvider {
        let algorithm = config.algorithm;
        let provider = test_provider_with_config(config);
        let jwk: Jwk = serde_json::from_value(jwk).unwrap();
        let key = validated_decoding_key(&jwk, algorithm).unwrap();
        let kid = jwk.common.key_id.clone().unwrap();
        provider.keys.cache.write().unwrap().keys.insert(kid, key);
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

            // Another algorithm with the same `kid`, even if the signature is valid for its key.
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

        // 1024-bit RSA: applicable but weak.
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

        // Other purposes or other algorithms with the same key type: ignored.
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
            .keys
            .cache
            .write()
            .unwrap()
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
                "access tokens carry no profile by default"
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

            // An access token is not valid where ID tokens are expected, nor vice versa.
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

    /// OAuth access tokens for the MCP resource (RFC 9068): the same issuer and keys as the
    /// API, but a different audience and token type.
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
            provider
                .keys
                .cache
                .write()
                .unwrap()
                .keys
                .insert("key-1".into(), key);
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
            // `aud` as a list (Better Auth adds userinfo with the openid scope).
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
                // API session JWT: another audience and no access token `typ`.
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
                // An ID token or a generic JWT with the correct audience.
                (None, access(serde_json::json!({}))),
                (Some("JWT"), access(serde_json::json!({}))),
                // `client_credentials`: the client is the `sub`.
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
