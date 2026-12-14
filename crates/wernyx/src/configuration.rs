use std::{ops::RangeInclusive, time::Duration};

use axum::http::HeaderValue;

use crate::{error::ConfigError, runtime::Runtime};

/// Limits and policies applied to the composed router, both over HTTP and on Lambda.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HttpConfiguration {
    pub request_timeout: Duration,
    /// Browser origins allowed by CORS; `None` adds no CORS headers.
    pub cors_origins: Option<Vec<HeaderValue>>,
    /// Records `http.server.active_requests`; decided by the runtime
    /// (see [`Runtime::state_metrics`]).
    pub state_metrics: bool,
}

impl Default for HttpConfiguration {
    fn default() -> Self {
        Self {
            request_timeout: Duration::from_secs(DEFAULT_REQUEST_TIMEOUT_SECONDS),
            cors_origins: None,
            state_metrics: true,
        }
    }
}

const DEFAULT_REQUEST_TIMEOUT_SECONDS: u64 = 30;

impl HttpConfiguration {
    pub fn from_env(runtime: &Runtime) -> Result<Self, ConfigError> {
        Ok(Self {
            state_metrics: runtime.state_metrics(),
            request_timeout: seconds(
                "REQUEST_TIMEOUT_SECONDS",
                DEFAULT_REQUEST_TIMEOUT_SECONDS,
                1..=900,
            )?,
            cors_origins: optional("CORS_ALLOWED_ORIGINS")?
                .map(|value| parse_origins(&value))
                .transpose()
                .map_err(|error| ConfigError::of("CORS_ALLOWED_ORIGINS", error.to_string()))?,
        })
    }
}

/// Comma-separated list of exact origins in canonical form (`https://app.example.com`).
///
/// Wildcards, paths, trailing slashes, explicit default ports and uppercase hosts are
/// rejected: the browser always sends the canonical form, and an entry that does not
/// match it would never authorize anything.
fn parse_origins(value: &str) -> anyhow::Result<Vec<HeaderValue>> {
    let mut origins = Vec::new();
    for entry in value.split(',').map(str::trim) {
        anyhow::ensure!(
            entry != "*",
            "CORS_ALLOWED_ORIGINS does not accept *: list the allowed origins"
        );
        let url =
            url::Url::parse(entry).map_err(|_| anyhow::anyhow!("Invalid CORS origin: {entry}"))?;
        anyhow::ensure!(
            matches!(url.scheme(), "http" | "https"),
            "Invalid CORS origin: {entry} (only http or https)"
        );
        let canonical = url.origin().ascii_serialization();
        anyhow::ensure!(
            canonical == entry,
            "Non-canonical CORS origin: {entry} (use {canonical}, without path or trailing slash)"
        );
        let header = HeaderValue::from_str(entry)
            .map_err(|_| anyhow::anyhow!("Invalid CORS origin: {entry}"))?;
        if !origins.contains(&header) {
            origins.push(header);
        }
    }
    Ok(origins)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LogFormat {
    Json,
    Text,
}

/// Read before the rest of the configuration so the subscriber can be installed first.
pub(crate) struct LoggingConfiguration {
    pub format: LogFormat,
    /// `RUST_LOG` directives; `None` is equivalent to `info`.
    pub filter: Option<String>,
}

impl LoggingConfiguration {
    pub fn from_env() -> Result<Self, ConfigError> {
        let format = match optional("LOG_FORMAT")?.as_deref() {
            None | Some("json") => LogFormat::Json,
            Some("text") => LogFormat::Text,
            Some(_) => {
                return Err(ConfigError::of(
                    "LOG_FORMAT",
                    "LOG_FORMAT must be json or text",
                ));
            }
        };
        Ok(Self {
            format,
            filter: optional("RUST_LOG")?,
        })
    }
}

/// Provider selected with `AUTH_PROVIDER` and its configuration, validated without network access.
pub(crate) enum AuthConfiguration {
    /// `jwt`, `better-auth-jwt` and `cognito`: the same verifier with different configuration.
    #[cfg(feature = "auth-jwt")]
    Jwt(crate::auth::providers::jwt::JwtConfig),
}

impl AuthConfiguration {
    pub fn from_env() -> Result<Self, ConfigError> {
        match required("AUTH_PROVIDER")?.as_str() {
            "jwt" => {
                #[cfg(feature = "auth-jwt")]
                {
                    use crate::auth::providers::jwt::{Audience, JwtConfig};
                    let mut config = JwtConfig::new(
                        required("AUTH_JWT_ALGORITHM")?.parse()?,
                        required("AUTH_ISSUER")?,
                        Audience::Aud(required("AUTH_AUDIENCE")?),
                        required("AUTH_JWKS_URL")?,
                    );
                    if let Some(name) = optional("AUTH_JWT_NAME_CLAIM")? {
                        config.profile_claims.name = name;
                    }
                    if let Some(email) = optional("AUTH_JWT_EMAIL_CLAIM")? {
                        config.profile_claims.email = email;
                    }
                    Self::jwt(config)
                }
                #[cfg(not(feature = "auth-jwt"))]
                return Err(ConfigError::of(
                    "AUTH_PROVIDER",
                    "The provider requires building with --features auth-jwt",
                ));
            }
            "better-auth-jwt" => {
                #[cfg(feature = "auth-better-auth-jwt")]
                {
                    Self::jwt(crate::auth::providers::jwt::JwtConfig::better_auth(
                        required("AUTH_ISSUER")?,
                        required("AUTH_AUDIENCE")?,
                        required("AUTH_JWKS_URL")?,
                    ))
                }
                #[cfg(not(feature = "auth-better-auth-jwt"))]
                return Err(ConfigError::of(
                    "AUTH_PROVIDER",
                    "The provider requires building with --features auth-better-auth-jwt",
                ));
            }
            "cognito" => {
                #[cfg(feature = "auth-cognito")]
                {
                    use crate::auth::providers::jwt::{CognitoTokenUse, JwtConfig};
                    let token_use = match required("AUTH_COGNITO_TOKEN_USE")?.as_str() {
                        "access" => CognitoTokenUse::Access,
                        "id" => CognitoTokenUse::Id,
                        _ => {
                            return Err(ConfigError::of(
                                "AUTH_COGNITO_TOKEN_USE",
                                "AUTH_COGNITO_TOKEN_USE must be access or id",
                            ));
                        }
                    };
                    Self::jwt(JwtConfig::cognito(
                        &required("AUTH_COGNITO_USER_POOL_ID")?,
                        &required("AUTH_COGNITO_CLIENT_ID")?,
                        token_use,
                    )?)
                }
                #[cfg(not(feature = "auth-cognito"))]
                return Err(ConfigError::of(
                    "AUTH_PROVIDER",
                    "The provider requires building with --features auth-cognito",
                ));
            }
            _ => Err(ConfigError::of(
                "AUTH_PROVIDER",
                "AUTH_PROVIDER must be better-auth-jwt, cognito or jwt",
            )),
        }
    }

    /// Common cache and timing settings, and full validation before any download.
    #[cfg(feature = "auth-jwt")]
    fn jwt(mut config: crate::auth::providers::jwt::JwtConfig) -> Result<Self, ConfigError> {
        config.cache_ttl = seconds("AUTH_JWKS_CACHE_SECONDS", 300, 5..=3600)?;
        config.max_stale = seconds("AUTH_JWKS_MAX_STALE_SECONDS", 3600, 0..=86_400)?;
        config.request_timeout = seconds("AUTH_HTTP_TIMEOUT_SECONDS", 5, 1..=60)?;
        config.validate()?;
        Ok(Self::Jwt(config))
    }
}

pub(crate) fn required(name: &'static str) -> Result<String, ConfigError> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ConfigError::of(name, format!("Missing required configuration: {name}")))
}

/// Optional variable: absent or empty means not configured.
pub(crate) fn optional(name: &'static str) -> Result<Option<String>, ConfigError> {
    match std::env::var(name) {
        Ok(value) if value.is_empty() => Ok(None),
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(_) => Err(ConfigError::of(
            name,
            format!("Invalid configuration: {name}"),
        )),
    }
}

/// Duration in whole seconds within `range`; the error does not include the received value.
pub(crate) fn seconds(
    name: &'static str,
    default: u64,
    range: RangeInclusive<u64>,
) -> Result<Duration, ConfigError> {
    parse_seconds(name, optional(name)?.as_deref(), default, range)
}

fn parse_seconds(
    name: &'static str,
    value: Option<&str>,
    default: u64,
    range: RangeInclusive<u64>,
) -> Result<Duration, ConfigError> {
    let Some(value) = value else {
        return Ok(Duration::from_secs(default));
    };
    Ok(Duration::from_secs(parse_integer(
        name, value, range, "seconds",
    )?))
}

/// Unsigned integer within `range`; `unit` only appears in the message, which does not
/// include the received value.
pub(crate) fn parse_integer(
    name: &'static str,
    value: &str,
    range: RangeInclusive<u64>,
    unit: &str,
) -> Result<u64, ConfigError> {
    // `u64::from_str` accepts a leading `+`; require digits only.
    Some(value)
        .filter(|value| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|number| range.contains(number))
        .ok_or_else(|| {
            ConfigError::of(
                name,
                format!(
                    "Invalid numeric configuration: {name} (range {}–{} {unit})",
                    range.start(),
                    range.end()
                ),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cors_origins_accept_exact_canonical_origins() {
        let origins =
            parse_origins("https://app.example.com, http://localhost:5173,https://app.example.com")
                .unwrap();
        assert_eq!(
            origins,
            [
                HeaderValue::from_static("https://app.example.com"),
                HeaderValue::from_static("http://localhost:5173"),
            ]
        );
    }

    #[test]
    fn cors_origins_reject_wildcards_and_non_canonical_values() {
        for invalid in [
            "*",
            "https://app.example.com/",
            "https://app.example.com/path",
            "https://App.example.com",
            "https://app.example.com:443",
            "ftp://app.example.com",
            "app.example.com",
            "https://a.example.com,,https://b.example.com",
            "https://user@app.example.com",
        ] {
            assert!(parse_origins(invalid).is_err(), "accepted {invalid}");
        }
    }

    #[test]
    fn missing_seconds_use_default() {
        assert_eq!(
            parse_seconds("X", None, 7, 1..=10).unwrap(),
            Duration::from_secs(7)
        );
    }

    #[test]
    fn seconds_accept_range_boundaries_and_reject_invalid_values_without_echoing_them() {
        for (value, expected) in [("1", 1), ("10", 10)] {
            assert_eq!(
                parse_seconds("X", Some(value), 7, 1..=10).unwrap(),
                Duration::from_secs(expected)
            );
        }
        for value in ["0", "11", "-1", "+5", " 5", "5.0", "abc"] {
            let error = parse_seconds("X", Some(value), 7, 1..=10)
                .unwrap_err()
                .to_string();
            assert_eq!(
                error,
                "Invalid numeric configuration: X (range 1–10 seconds)"
            );
        }
    }
}
