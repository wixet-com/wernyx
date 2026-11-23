use std::{ops::RangeInclusive, time::Duration};

use axum::http::HeaderValue;

use crate::{error::ConfigError, runtime::Runtime};

/// Límites y políticas aplicados al router compuesto, tanto en HTTP como en Lambda.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HttpConfiguration {
    pub request_timeout: Duration,
    /// Orígenes de navegador autorizados por CORS; `None` no añade cabeceras CORS.
    pub cors_origins: Option<Vec<HeaderValue>>,
    /// Registra `http.server.active_requests`; lo decide el runtime
    /// (ver [`Runtime::state_metrics`]).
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
    pub fn from_env() -> Result<Self, ConfigError> {
        let format = match optional("LOG_FORMAT")?.as_deref() {
            None | Some("json") => LogFormat::Json,
            Some("text") => LogFormat::Text,
            Some(_) => {
                return Err(ConfigError::of(
                    "LOG_FORMAT",
                    "LOG_FORMAT debe ser json o text",
                ));
            }
        };
        Ok(Self {
            format,
            filter: optional("RUST_LOG")?,
        })
    }
}

/// Provider elegido con `AUTH_PROVIDER` y su configuración, validada sin acceder a la red.
pub(crate) enum AuthConfiguration {
    #[cfg(feature = "auth-aws-gateway")]
    AwsGateway(crate::auth::providers::aws_gateway::AwsGatewayConfig),
    /// `jwt`, `better-auth-jwt` y `cognito`: el mismo verificador con distinta configuración.
    #[cfg(feature = "auth-jwt")]
    Jwt(crate::auth::providers::jwt::JwtConfig),
}

impl AuthConfiguration {
    /// `lambda`: si el runtime elegido es Lambda (ver [`Runtime::is_lambda`]).
    pub fn from_env(_lambda: bool) -> Result<Self, ConfigError> {
        match required("AUTH_PROVIDER")?.as_str() {
            "aws-gateway" => {
                #[cfg(feature = "auth-aws-gateway")]
                {
                    // Fuera de Lambda nunca llega el contexto del authorizer, y las cabeceras
                    // del cliente (incluidas las de Lambda Web Adapter) no son confiables: todas
                    // las rutas protegidas responderían 401.
                    crate::error::ensure_config!(
                        _lambda,
                        "AUTH_PROVIDER",
                        "AUTH_PROVIDER=aws-gateway requiere el runtime Lambda: el contexto del \
                         authorizer solo llega en invocaciones de Lambda"
                    );
                    let config = crate::auth::providers::aws_gateway::AwsGatewayConfig::new(
                        required("AUTH_AWS_API_ID")?,
                        required("AUTH_AWS_ACCOUNT_ID")?,
                        required("AUTH_ISSUER")?,
                    );
                    config.validate()?;
                    Ok(Self::AwsGateway(config))
                }
                #[cfg(not(feature = "auth-aws-gateway"))]
                return Err(ConfigError::of(
                    "AUTH_PROVIDER",
                    "El provider requiere compilar con --features auth-aws-gateway",
                ));
            }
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
                    "El provider requiere compilar con --features auth-jwt",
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
                    "El provider requiere compilar con --features auth-better-auth-jwt",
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
                                "AUTH_COGNITO_TOKEN_USE debe ser access o id",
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
                    "El provider requiere compilar con --features auth-cognito",
                ));
            }
            _ => Err(ConfigError::of(
                "AUTH_PROVIDER",
                "AUTH_PROVIDER debe ser better-auth-jwt, cognito, jwt o aws-gateway",
            )),
        }
    }

    /// Caché y tiempos comunes, y validación completa antes de cualquier descarga.
    #[cfg(feature = "auth-jwt")]
    fn jwt(mut config: crate::auth::providers::jwt::JwtConfig) -> Result<Self, ConfigError> {
        config.cache_ttl = seconds("AUTH_JWKS_CACHE_SECONDS", 300, 5..=3600)?;
        config.request_timeout = seconds("AUTH_HTTP_TIMEOUT_SECONDS", 5, 1..=60)?;
        config.validate()?;
        Ok(Self::Jwt(config))
    }

    pub async fn build<R: crate::auth::UserResolver>(
        &self,
        _resolver: R,
    ) -> Result<crate::auth::AuthService<R::User>, crate::Error> {
        #[cfg(any(feature = "auth-aws-gateway", feature = "auth-jwt"))]
        use crate::auth::AuthService;
        match self {
            #[cfg(feature = "auth-aws-gateway")]
            Self::AwsGateway(config) => {
                let provider =
                    crate::auth::providers::aws_gateway::AwsGatewayProvider::new(config.clone())?;
                Ok(AuthService::new(provider, _resolver))
            }
            #[cfg(feature = "auth-jwt")]
            Self::Jwt(config) => {
                let provider =
                    crate::auth::providers::jwt::JwtProvider::new(config.clone()).await?;
                Ok(AuthService::new(provider, _resolver))
            }
            #[cfg(not(any(feature = "auth-aws-gateway", feature = "auth-jwt")))]
            _ => Err(ConfigError::of(
                "AUTH_PROVIDER",
                "No hay providers de autenticación compilados",
            )
            .into()),
        }
    }
}

pub(crate) fn required(name: &'static str) -> Result<String, ConfigError> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ConfigError::of(name, format!("Falta configuración obligatoria: {name}")))
}

/// Variable opcional: ausente o vacía equivale a no configurada.
pub(crate) fn optional(name: &'static str) -> Result<Option<String>, ConfigError> {
    match std::env::var(name) {
        Ok(value) if value.is_empty() => Ok(None),
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(_) => Err(ConfigError::of(
            name,
            format!("Configuración inválida: {name}"),
        )),
    }
}

/// Duración en segundos enteros dentro de `range`; no incluye el valor recibido en el error.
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
        name, value, range, "segundos",
    )?))
}

/// Entero sin signo dentro de `range`; `unit` solo aparece en el mensaje, que no incluye el
/// valor recibido.
pub(crate) fn parse_integer(
    name: &'static str,
    value: &str,
    range: RangeInclusive<u64>,
    unit: &str,
) -> Result<u64, ConfigError> {
    // `u64::from_str` acepta un `+` inicial; exigir solo dígitos.
    Some(value)
        .filter(|value| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|number| range.contains(number))
        .ok_or_else(|| {
            ConfigError::of(
                name,
                format!(
                    "Configuración numérica inválida: {name} (rango {}–{} {unit})",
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
