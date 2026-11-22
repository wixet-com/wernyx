use std::{ops::RangeInclusive, time::Duration};

use axum::http::HeaderValue;

use crate::pagination::CursorSigner;

pub(super) struct Configuration {
    pub database_url: String,
    pub cursor_signer: CursorSigner,
    pub auth: AuthConfiguration,
    pub http: HttpConfiguration,
}

/// Límites y políticas aplicados al router compuesto, tanto en HTTP como en Lambda.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HttpConfiguration {
    pub request_timeout: Duration,
    /// Orígenes de navegador autorizados por CORS; `None` no añade cabeceras CORS.
    pub cors_origins: Option<Vec<HeaderValue>>,
}

impl Default for HttpConfiguration {
    fn default() -> Self {
        Self {
            request_timeout: Duration::from_secs(DEFAULT_REQUEST_TIMEOUT_SECONDS),
            cors_origins: None,
        }
    }
}

const DEFAULT_REQUEST_TIMEOUT_SECONDS: u64 = 30;

impl HttpConfiguration {
    fn from_env() -> anyhow::Result<Self> {
        Ok(Self {
            request_timeout: seconds(
                "REQUEST_TIMEOUT_SECONDS",
                DEFAULT_REQUEST_TIMEOUT_SECONDS,
                1..=900,
            )?,
            cors_origins: optional("CORS_ALLOWED_ORIGINS")?
                .map(|value| parse_origins(&value))
                .transpose()?,
        })
    }
}

/// Lista separada por comas de orígenes exactos en forma canónica (`https://app.example.com`).
///
/// Se rechazan comodines, rutas, barras finales, puertos por defecto explícitos y
/// mayúsculas en el host: el navegador envía siempre la forma canónica y una entrada que
/// no coincide con ella nunca autorizaría nada.
fn parse_origins(value: &str) -> anyhow::Result<Vec<HeaderValue>> {
    let mut origins = Vec::new();
    for entry in value.split(',').map(str::trim) {
        anyhow::ensure!(
            entry != "*",
            "CORS_ALLOWED_ORIGINS no admite *: enumerar los orígenes permitidos"
        );
        let url =
            url::Url::parse(entry).map_err(|_| anyhow::anyhow!("Origen CORS inválido: {entry}"))?;
        anyhow::ensure!(
            matches!(url.scheme(), "http" | "https"),
            "Origen CORS inválido: {entry} (solo http o https)"
        );
        let canonical = url.origin().ascii_serialization();
        anyhow::ensure!(
            canonical == entry,
            "Origen CORS no canónico: {entry} (usar {canonical}, sin ruta ni barra final)"
        );
        let header = HeaderValue::from_str(entry)
            .map_err(|_| anyhow::anyhow!("Origen CORS inválido: {entry}"))?;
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

/// Se lee antes que el resto de la configuración para poder instalar el subscriber primero.
pub(crate) struct LoggingConfiguration {
    pub format: LogFormat,
    /// Directivas de `RUST_LOG`; `None` equivale a `info`.
    pub filter: Option<String>,
}

impl LoggingConfiguration {
    pub fn from_env() -> anyhow::Result<Self> {
        let format = match optional("LOG_FORMAT")?.as_deref() {
            None | Some("json") => LogFormat::Json,
            Some("text") => LogFormat::Text,
            Some(_) => anyhow::bail!("LOG_FORMAT debe ser json o text"),
        };
        Ok(Self {
            format,
            filter: optional("RUST_LOG")?,
        })
    }
}

impl Configuration {
    pub fn from_env() -> anyhow::Result<Self> {
        let database_url = required("DATABASE_URL")?;
        let encoded_key = required("CURSOR_HMAC_KEY")?;
        let cursor_signer = CursorSigner::from_base64(&encoded_key)?;
        let auth = AuthConfiguration::from_env()?;
        let http = HttpConfiguration::from_env()?;
        Ok(Self {
            database_url,
            cursor_signer,
            auth,
            http,
        })
    }
}

pub(super) enum AuthConfiguration {
    #[cfg(feature = "auth-aws-gateway")]
    AwsGateway(crate::auth::providers::aws_gateway::AwsGatewayConfig),
    #[cfg(feature = "auth-better-auth-jwt")]
    BetterAuth(crate::auth::providers::better_auth::BetterAuthConfig),
}

impl AuthConfiguration {
    fn from_env() -> anyhow::Result<Self> {
        match required("AUTH_PROVIDER")?.as_str() {
            "aws-gateway" => {
                #[cfg(feature = "auth-aws-gateway")]
                {
                    Ok(Self::AwsGateway(
                        crate::auth::providers::aws_gateway::AwsGatewayConfig {
                            api_id: required("AUTH_AWS_API_ID")?,
                            account_id: required("AUTH_AWS_ACCOUNT_ID")?,
                            issuer: required("AUTH_ISSUER")?,
                        },
                    ))
                }
                #[cfg(not(feature = "auth-aws-gateway"))]
                anyhow::bail!("El provider requiere compilar con --features auth-aws-gateway")
            }
            "better-auth-jwt" => {
                #[cfg(feature = "auth-better-auth-jwt")]
                {
                    Ok(Self::BetterAuth(
                        crate::auth::providers::better_auth::BetterAuthConfig {
                            issuer: required("AUTH_ISSUER")?,
                            audience: required("AUTH_AUDIENCE")?,
                            jwks_url: required("AUTH_JWKS_URL")?,
                            cache_ttl: seconds("AUTH_JWKS_CACHE_SECONDS", 300, 5..=3600)?,
                            request_timeout: seconds("AUTH_HTTP_TIMEOUT_SECONDS", 5, 1..=60)?,
                        },
                    ))
                }
                #[cfg(not(feature = "auth-better-auth-jwt"))]
                anyhow::bail!("El provider requiere compilar con --features auth-better-auth-jwt")
            }
            _ => anyhow::bail!("AUTH_PROVIDER debe ser aws-gateway o better-auth-jwt"),
        }
    }

    pub async fn build<R: crate::auth::UserResolver>(
        &self,
        _resolver: R,
    ) -> anyhow::Result<crate::auth::AuthService<R::User>> {
        #[cfg(any(feature = "auth-aws-gateway", feature = "auth-better-auth-jwt"))]
        use crate::auth::AuthService;
        match self {
            #[cfg(feature = "auth-aws-gateway")]
            Self::AwsGateway(config) => {
                let provider =
                    crate::auth::providers::aws_gateway::AwsGatewayProvider::new(config.clone())?;
                Ok(AuthService::new(provider, _resolver))
            }
            #[cfg(feature = "auth-better-auth-jwt")]
            Self::BetterAuth(config) => {
                let provider =
                    crate::auth::providers::better_auth::BetterAuthProvider::new(config.clone())
                        .await?;
                Ok(AuthService::new(provider, _resolver))
            }
            #[cfg(not(any(feature = "auth-aws-gateway", feature = "auth-better-auth-jwt")))]
            _ => anyhow::bail!("No hay providers de autenticación compilados"),
        }
    }
}

fn required(name: &str) -> anyhow::Result<String> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow::anyhow!("Falta configuración obligatoria: {name}"))
}

/// Variable opcional: ausente o vacía equivale a no configurada.
fn optional(name: &str) -> anyhow::Result<Option<String>> {
    match std::env::var(name) {
        Ok(value) if value.is_empty() => Ok(None),
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(_) => anyhow::bail!("Configuración inválida: {name}"),
    }
}

/// Duración en segundos enteros dentro de `range`; no incluye el valor recibido en el error.
pub(crate) fn seconds(
    name: &str,
    default: u64,
    range: RangeInclusive<u64>,
) -> anyhow::Result<Duration> {
    parse_seconds(name, optional(name)?.as_deref(), default, range)
}

fn parse_seconds(
    name: &str,
    value: Option<&str>,
    default: u64,
    range: RangeInclusive<u64>,
) -> anyhow::Result<Duration> {
    let Some(value) = value else {
        return Ok(Duration::from_secs(default));
    };
    // `u64::from_str` acepta un `+` inicial; exigir solo dígitos.
    let seconds = Some(value)
        .filter(|value| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|seconds| range.contains(seconds))
        .ok_or_else(|| {
            anyhow::anyhow!(
                "Configuración numérica inválida: {name} (rango {}–{} segundos)",
                range.start(),
                range.end()
            )
        })?;
    Ok(Duration::from_secs(seconds))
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
            assert!(parse_origins(invalid).is_err(), "aceptó {invalid}");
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
                "Configuración numérica inválida: X (rango 1–10 segundos)"
            );
        }
    }
}
