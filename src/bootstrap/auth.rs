//! Selección explícita de un único provider. Nunca hay fallback de credenciales.

#[cfg(feature = "auth-better-auth-jwt")]
use std::time::Duration;

use crate::{
    modules::users::{domain::model::AppUser, infrastructure::PostgresUserRepository},
    shared::auth::AuthService,
};

fn required(name: &str) -> anyhow::Result<String> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow::anyhow!("Falta configuración obligatoria: {name}"))
}

#[cfg(feature = "auth-better-auth-jwt")]
fn duration(name: &str, default: u64) -> anyhow::Result<Duration> {
    match std::env::var(name) {
        Ok(value) => Ok(Duration::from_secs(value.parse().map_err(|_| {
            anyhow::anyhow!("Configuración numérica inválida: {name}")
        })?)),
        Err(std::env::VarError::NotPresent) => Ok(Duration::from_secs(default)),
        Err(_) => anyhow::bail!("Configuración inválida: {name}"),
    }
}

pub async fn from_env(_resolver: PostgresUserRepository) -> anyhow::Result<AuthService<AppUser>> {
    let provider = required("AUTH_PROVIDER")?;
    match provider.as_str() {
        "aws-gateway" => {
            #[cfg(feature = "auth-aws-gateway")]
            {
                use crate::shared::auth::providers::aws_gateway::{
                    AwsGatewayConfig, AwsGatewayProvider,
                };
                let provider = AwsGatewayProvider::new(AwsGatewayConfig {
                    api_id: required("AUTH_AWS_API_ID")?,
                    account_id: required("AUTH_AWS_ACCOUNT_ID")?,
                    issuer: required("AUTH_ISSUER")?,
                })?;
                Ok(AuthService::new(provider, _resolver))
            }
            #[cfg(not(feature = "auth-aws-gateway"))]
            anyhow::bail!("El provider requiere compilar con --features auth-aws-gateway")
        }
        "better-auth-jwt" => {
            #[cfg(feature = "auth-better-auth-jwt")]
            {
                use crate::shared::auth::providers::better_auth::{
                    BetterAuthConfig, BetterAuthProvider,
                };
                let provider = BetterAuthProvider::new(BetterAuthConfig {
                    issuer: required("AUTH_ISSUER")?,
                    audience: required("AUTH_AUDIENCE")?,
                    jwks_url: required("AUTH_JWKS_URL")?,
                    cache_ttl: duration("AUTH_JWKS_CACHE_SECONDS", 300)?,
                    request_timeout: duration("AUTH_HTTP_TIMEOUT_SECONDS", 5)?,
                })
                .await?;
                Ok(AuthService::new(provider, _resolver))
            }
            #[cfg(not(feature = "auth-better-auth-jwt"))]
            anyhow::bail!("El provider requiere compilar con --features auth-better-auth-jwt")
        }
        _ => anyhow::bail!("AUTH_PROVIDER debe ser aws-gateway o better-auth-jwt"),
    }
}
