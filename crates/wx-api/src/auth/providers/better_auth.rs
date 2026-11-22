use std::{
    collections::HashMap,
    net::IpAddr,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::Context;
use axum::http::{header::AUTHORIZATION, request::Parts};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use jsonwebtoken::{
    Algorithm, DecodingKey, Validation, decode, decode_header,
    jwk::{AlgorithmParameters, Jwk},
};
use serde::Deserialize;
use tokio::sync::Mutex;

use super::super::{AuthIdentity, AuthenticationProvider, auth_profile};
use crate::http::ApiError;

const MAX_TOKEN_BYTES: usize = 16 * 1024;
const MAX_JWKS_BYTES: usize = 256 * 1024;
const MAX_JWKS_KEYS: usize = 64;
const UNKNOWN_KID_REFRESH_COOLDOWN: Duration = Duration::from_secs(30);
const CLOCK_LEEWAY_SECONDS: u64 = 30;

#[derive(Clone, Debug)]
pub struct BetterAuthConfig {
    pub issuer: String,
    pub audience: String,
    pub jwks_url: String,
    pub cache_ttl: Duration,
    pub request_timeout: Duration,
}

impl BetterAuthConfig {
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.issuer.trim().is_empty(), "issuer must not be empty");
        anyhow::ensure!(
            !self.audience.trim().is_empty(),
            "audience must not be empty"
        );
        anyhow::ensure!(
            self.issuer.len() <= 2048,
            "issuer must be at most 2048 bytes"
        );
        anyhow::ensure!(
            self.audience.len() <= 2048,
            "audience must be at most 2048 bytes"
        );
        anyhow::ensure!(
            self.cache_ttl >= Duration::from_secs(5) && self.cache_ttl <= Duration::from_secs(3600),
            "cache_ttl must be between 5 and 3600 seconds"
        );
        anyhow::ensure!(
            !self.request_timeout.is_zero() && self.request_timeout <= Duration::from_secs(60),
            "request_timeout must be between 1ns and 60 seconds"
        );

        let url = reqwest::Url::parse(&self.jwks_url).context("invalid JWKS URL")?;
        anyhow::ensure!(
            url.username().is_empty() && url.password().is_none(),
            "JWKS URL must not contain credentials"
        );
        anyhow::ensure!(
            url.query().is_none() && url.fragment().is_none(),
            "JWKS URL must not contain a query or fragment"
        );
        let local_http =
            url.scheme() == "http" && is_loopback_host(url.host_str().unwrap_or_default());
        anyhow::ensure!(
            url.scheme() == "https" || local_http,
            "JWKS URL must use HTTPS except for loopback HTTP"
        );
        anyhow::ensure!(url.host_str().is_some(), "JWKS URL must have a host");
        Ok(())
    }
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

#[derive(Clone)]
pub struct BetterAuthProvider {
    config: BetterAuthConfig,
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

impl BetterAuthProvider {
    pub async fn new(config: BetterAuthConfig) -> anyhow::Result<Self> {
        config.validate()?;
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(config.request_timeout)
            .build()?;
        let keys = fetch_keys(&client, &config.jwks_url).await?;
        let now = Instant::now();
        Ok(Self {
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

        match fetch_keys(&self.client, &self.config.jwks_url).await {
            Ok(keys) => {
                let mut cache = self.cache.lock().await;
                cache.keys = keys;
                let now = Instant::now();
                cache.fetched_at = now;
                cache.last_unknown_refresh = now;
                cache.failed_refresh_at = None;
            }
            Err(error) => {
                tracing::warn!(error = format!("{error:#}"), "No se pudo refrescar el JWKS");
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

impl AuthenticationProvider for BetterAuthProvider {
    async fn authenticate(&self, parts: &Parts) -> Result<Option<AuthIdentity>, ApiError> {
        let mut headers = parts.headers.get_all(AUTHORIZATION).iter();
        let Some(value) = headers.next() else {
            return Ok(None);
        };
        if headers.next().is_some() {
            return Err(ApiError::Unauthorized);
        }
        let value = value.to_str().map_err(|_| ApiError::Unauthorized)?;
        let Some((scheme, token)) = value.split_once(' ') else {
            return Err(ApiError::Unauthorized);
        };
        if !scheme.eq_ignore_ascii_case("Bearer") || token.is_empty() {
            return Err(ApiError::Unauthorized);
        }
        if token.len() > MAX_TOKEN_BYTES || token.bytes().any(|b| b.is_ascii_whitespace()) {
            return Err(ApiError::Unauthorized);
        }
        let header = decode_header(token).map_err(|_| ApiError::Unauthorized)?;
        if header.alg != Algorithm::EdDSA {
            return Err(ApiError::Unauthorized);
        }
        let kid = header
            .kid
            .as_deref()
            .filter(|kid| !kid.is_empty() && kid.len() <= 256)
            .ok_or(ApiError::Unauthorized)?;
        let key = self.key_for(kid).await?;
        let mut validation = Validation::new(Algorithm::EdDSA);
        validation.leeway = CLOCK_LEEWAY_SECONDS;
        validation.validate_nbf = true;
        validation.set_issuer(&[self.config.issuer.as_str()]);
        validation.set_audience(&[self.config.audience.as_str()]);
        validation.required_spec_claims.extend([
            "iss".into(),
            "aud".into(),
            "sub".into(),
            "iat".into(),
        ]);
        let claims = decode::<TokenClaims>(token, &key, &validation)
            .map_err(|_| ApiError::Unauthorized)?
            .claims;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| ApiError::Unauthorized)?
            .as_secs();
        if claims.iat > now.saturating_add(CLOCK_LEEWAY_SECONDS)
            || claims.sub.is_empty()
            || claims.sub.len() > 512
            || claims.sub.chars().any(char::is_control)
        {
            return Err(ApiError::Unauthorized);
        }
        if claims.iss != self.config.issuer {
            return Err(ApiError::Unauthorized);
        }
        let profile =
            auth_profile(claims.name, claims.email).map_err(|_| ApiError::Unauthorized)?;
        Ok(Some(AuthIdentity {
            issuer: claims.iss,
            subject: claims.sub,
            profile,
        }))
    }
}

#[derive(Deserialize, serde::Serialize)]
struct TokenClaims {
    iss: String,
    sub: String,
    iat: u64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    email: Option<String>,
}

async fn fetch_keys(
    client: &reqwest::Client,
    url: &str,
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
    let document: serde_json::Value = serde_json::from_slice(&body)?;
    let keys = document
        .get("keys")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("JWKS keys must be an array"))?;
    anyhow::ensure!(keys.len() <= MAX_JWKS_KEYS, "JWKS contains too many keys");
    let mut output = HashMap::new();
    for value in keys {
        let Some(()) = applicable_key(value)? else {
            continue;
        };
        let jwk: Jwk = serde_json::from_value(value.clone())?;
        let kid = jwk
            .common
            .key_id
            .as_deref()
            .filter(|kid| !kid.is_empty() && kid.len() <= 256)
            .ok_or_else(|| anyhow::anyhow!("applicable JWKS key has invalid kid"))?;
        anyhow::ensure!(!output.contains_key(kid), "duplicate applicable JWKS kid");
        let key = validated_decoding_key(&jwk)?;
        output.insert(kid.to_owned(), key);
    }
    anyhow::ensure!(
        !output.is_empty(),
        "JWKS contains no applicable signing keys"
    );
    Ok(output)
}

fn validated_decoding_key(jwk: &Jwk) -> anyhow::Result<DecodingKey> {
    if let AlgorithmParameters::OctetKeyPair(params) = &jwk.algorithm {
        anyhow::ensure!(
            params.curve == jsonwebtoken::jwk::EllipticCurve::Ed25519,
            "EdDSA key must use Ed25519"
        );
        let decoded = URL_SAFE_NO_PAD.decode(&params.x)?;
        anyhow::ensure!(
            decoded.len() == 32 && URL_SAFE_NO_PAD.encode(&decoded) == params.x,
            "Ed25519 public key must be canonical base64url and exactly 32 bytes"
        );
    } else {
        anyhow::bail!("applicable JWKS key has unsupported key type");
    }
    Ok(DecodingKey::from_jwk(jwk)?)
}

fn applicable_key(value: &serde_json::Value) -> anyhow::Result<Option<()>> {
    let Some(object) = value.as_object() else {
        return Ok(None);
    };
    if object.get("kty").and_then(serde_json::Value::as_str) != Some("OKP") {
        return Ok(None);
    }
    match object.get("alg") {
        None => (),
        Some(serde_json::Value::String(alg)) if alg == "EdDSA" => (),
        Some(_) => anyhow::bail!("incompatible algorithm on applicable JWKS key"),
    }
    if object
        .get("use")
        .is_some_and(|usage| usage.as_str() != Some("sig"))
    {
        return Ok(None);
    }
    if let Some(ops) = object.get("key_ops")
        && !ops
            .as_array()
            .is_some_and(|ops| ops.iter().any(|op| op.as_str() == Some("verify")))
    {
        return Ok(None);
    }
    Ok(Some(()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Router,
        body::Body,
        extract::State,
        http::{Response, StatusCode, header::LOCATION},
        routing::get,
    };
    use std::sync::{
        RwLock,
        atomic::{AtomicUsize, Ordering},
    };

    fn config(url: &str) -> BetterAuthConfig {
        BetterAuthConfig {
            issuer: "https://auth.example".into(),
            audience: "api".into(),
            jwks_url: url.into(),
            cache_ttl: Duration::from_secs(60),
            request_timeout: Duration::from_secs(5),
        }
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
            "better_auth/tests/fixtures/ed25519-private.pem"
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
        let provider = BetterAuthProvider::new(config(&server.url)).await.unwrap();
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
        let provider = BetterAuthProvider::new(config(&server.url)).await.unwrap();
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

    #[test]
    fn ed_only_jwks_metadata_and_key_shape_are_strict() {
        let valid = ed_jwk("ed");
        assert_eq!(applicable_key(&valid).unwrap(), Some(()));
        let mut no_jwk_algorithm = valid.clone();
        no_jwk_algorithm.as_object_mut().unwrap().remove("alg");
        assert_eq!(applicable_key(&no_jwk_algorithm).unwrap(), Some(()));
        for (field, value) in [
            ("crv", serde_json::json!("Ed448")),
            ("x", serde_json::json!("AQ")),
            ("alg", serde_json::json!("RS256")),
        ] {
            let mut invalid = valid.clone();
            invalid[field] = value;
            let result = applicable_key(&invalid).and_then(|applicable| {
                if applicable.is_none() {
                    anyhow::bail!("not applicable");
                }
                let jwk: Jwk = serde_json::from_value(invalid)?;
                validated_decoding_key(&jwk).map(|_| ())
            });
            assert!(result.is_err());
        }
        let mut padded = valid.clone();
        padded["x"] = serde_json::json!("pu6f8SrPGnFHhQgfOGTN33idLdGpw7oMXynAisjZQKU=");
        let jwk: Jwk = serde_json::from_value(padded).unwrap();
        assert!(validated_decoding_key(&jwk).is_err());
        assert_eq!(
            applicable_key(&serde_json::json!({"kty":"RSA"})).unwrap(),
            None
        );
        assert_eq!(
            applicable_key(&serde_json::json!({"kty":"oct"})).unwrap(),
            None
        );
        assert_eq!(
            applicable_key(&serde_json::json!({"kty":"OKP","crv":"Ed25519","x":"x","use":"enc"}))
                .unwrap(),
            None
        );
        assert_eq!(
            applicable_key(
                &serde_json::json!({"kty":"OKP","crv":"Ed25519","x":"x","key_ops":["sign"]})
            )
            .unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn failed_expiry_refresh_is_cooled_down_and_never_uses_stale_key() {
        let server = mock_server(fixture_jwks("key-1")).await;
        let provider = BetterAuthProvider::new(config(&server.url)).await.unwrap();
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
        let provider = BetterAuthProvider::new(config(&server.url)).await.unwrap();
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
        let provider = BetterAuthProvider::new(config(&server.url)).await.unwrap();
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
        let provider = BetterAuthProvider::new(config(&server.url)).await.unwrap();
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
        assert!(BetterAuthProvider::new(config(&server.url)).await.is_err());
        *server.state.status.write().unwrap() = StatusCode::OK;

        *server.state.status.write().unwrap() = StatusCode::FOUND;
        *server.state.redirect.write().unwrap() = Some("/evil".into());
        assert!(BetterAuthProvider::new(config(&server.url)).await.is_err());
        assert_eq!(server.state.requests.load(Ordering::SeqCst), 2);
        *server.state.status.write().unwrap() = StatusCode::OK;
        *server.state.redirect.write().unwrap() = None;

        *server.state.body.write().unwrap() = vec![b' '; MAX_JWKS_BYTES + 1];
        assert!(BetterAuthProvider::new(config(&server.url)).await.is_err());
        *server.state.body.write().unwrap() = serde_json::to_vec(&serde_json::json!({
            "keys": vec![serde_json::json!({"kty":"oct"}); MAX_JWKS_KEYS + 1]
        }))
        .unwrap();
        assert!(BetterAuthProvider::new(config(&server.url)).await.is_err());

        let key = fixture_jwk("duplicate");
        *server.state.body.write().unwrap() =
            serde_json::to_vec(&serde_json::json!({"keys":[key.clone(), key]})).unwrap();
        assert!(BetterAuthProvider::new(config(&server.url)).await.is_err());

        let mut weak_key = fixture_jwk("weak");
        weak_key["x"] = serde_json::Value::String("AQ".into());
        *server.state.body.write().unwrap() =
            serde_json::to_vec(&serde_json::json!({"keys":[weak_key]})).unwrap();
        assert!(BetterAuthProvider::new(config(&server.url)).await.is_err());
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

    fn test_provider() -> BetterAuthProvider {
        test_provider_with_config(config("https://auth.example/keys"))
    }

    fn test_provider_with_config(config: BetterAuthConfig) -> BetterAuthProvider {
        BetterAuthProvider {
            client: reqwest::Client::new(),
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
}
