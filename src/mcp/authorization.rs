//! Autorización de cada petición a `/mcp` y metadatos del recurso protegido (RFC 9728).
//!
//! Orden fijo: `Host` y `Origin`, token (firma, emisor, audiencia, tipo y usuario), scope y
//! usuario local. Solo una petición que lo supera todo llega a rmcp, con el usuario
//! hidratado en sus extensiones.

use std::{future::Future, pin::Pin, sync::Arc};

use axum::{
    Json, Router,
    extract::{Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::get,
};
use serde_json::json;

use super::{
    config::{METADATA_PATH, McpConfig, PATH},
    tools::READ_SCOPE,
};
use crate::{
    auth::{AuthIdentity, AuthenticatedUser, ResolverAdapter, bearer_token},
    http::{ApiError, ApiErrorResponse},
};

/// Access token verificado para el recurso MCP.
pub(crate) struct VerifiedToken {
    pub identity: AuthIdentity,
    /// Valores del claim `scope`.
    pub scopes: Vec<String>,
}

pub(crate) type VerifyFuture<'a> =
    Pin<Box<dyn Future<Output = Result<VerifiedToken, ApiError>> + Send + 'a>>;

/// Verificación del token del recurso: `Unauthorized` si no es válido,
/// `AuthenticationUnavailable` si no se pudo comprobar.
pub(crate) trait TokenVerifier: Send + Sync {
    fn verify<'a>(&'a self, token: &'a str) -> VerifyFuture<'a>;
}

#[cfg(feature = "auth-jwt")]
impl TokenVerifier for crate::auth::providers::jwt::ResourceVerifier {
    fn verify<'a>(&'a self, token: &'a str) -> VerifyFuture<'a> {
        Box::pin(crate::auth::providers::jwt::ResourceVerifier::verify(
            self, token,
        ))
    }
}

/// Usuario local de la petición, que lee el despacho de tools.
pub(crate) struct McpUser<U>(pub Arc<U>);

impl<U> Clone for McpUser<U> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

pub(crate) struct Authorization<U> {
    pub config: Arc<McpConfig>,
    pub allowed_origins: Arc<[HeaderValue]>,
    pub verifier: Arc<dyn TokenVerifier>,
    pub resolver: Arc<dyn ResolverAdapter<U>>,
}

impl<U> Clone for Authorization<U> {
    fn clone(&self) -> Self {
        Self {
            config: Arc::clone(&self.config),
            allowed_origins: Arc::clone(&self.allowed_origins),
            verifier: Arc::clone(&self.verifier),
            resolver: Arc::clone(&self.resolver),
        }
    }
}

pub(crate) async fn authorize<U: AuthenticatedUser>(
    State(authorization): State<Authorization<U>>,
    request: Request,
    next: Next,
) -> Response {
    let (mut parts, body) = request.into_parts();
    if !authorization.config.host_matches(&parts) {
        return rejected(
            "host_not_allowed",
            "El host de la petición no está permitido",
        );
    }
    // Los clientes nativos no envían `Origin`; un navegador sí, y solo se admiten los
    // orígenes de `CORS_ALLOWED_ORIGINS` (MCP exige validarlo).
    if let Some(origin) = parts.headers.get(header::ORIGIN)
        && !authorization.allowed_origins.contains(origin)
    {
        return rejected(
            "origin_not_allowed",
            "El origen de la petición no está permitido",
        );
    }
    let config = &authorization.config;
    let token = match bearer_token(&parts) {
        Ok(Some(token)) => token,
        Ok(None) => return challenge(config, None),
        Err(_) => return challenge(config, Some("invalid_token")),
    };
    let verified = match authorization.verifier.verify(token).await {
        Ok(verified) => verified,
        Err(ApiError::AuthenticationUnavailable) => {
            return ApiError::AuthenticationUnavailable.into_response();
        }
        Err(_) => return challenge(config, Some("invalid_token")),
    };
    if !verified.scopes.iter().any(|scope| scope == READ_SCOPE) {
        return insufficient_scope(config);
    }
    let user = match authorization.resolver.resolve(&verified.identity).await {
        Ok(Some(user)) => user,
        // Identidad válida sin cuenta local (p. ej., sin email y nombre para el alta).
        Ok(None) => return ApiError::Forbidden.into_response(),
        Err(error) => return ApiError::Internal(error).into_response(),
    };
    crate::observability::record_user_id(user.id());
    parts.extensions.insert(McpUser(Arc::new(user)));
    next.run(Request::from_parts(parts, body)).await
}

/// `401` que inicia el flujo OAuth del cliente: dónde están los metadatos y qué scope pedir.
fn challenge(config: &McpConfig, error: Option<&str>) -> Response {
    let mut response = ApiError::Unauthorized.into_response();
    let error = error
        .map(|error| format!("error=\"{error}\", "))
        .unwrap_or_default();
    set_challenge(
        &mut response,
        format!(
            "Bearer {error}resource_metadata=\"{}\", scope=\"{READ_SCOPE}\"",
            config.metadata_url
        ),
    );
    response
}

/// `403` para un token válido sin el scope: el cliente puede pedir otro con más permisos.
fn insufficient_scope(config: &McpConfig) -> Response {
    let mut response = (
        StatusCode::FORBIDDEN,
        Json(error_body(
            "insufficient_scope",
            "El token no incluye el permiso necesario",
        )),
    )
        .into_response();
    set_challenge(
        &mut response,
        format!(
            "Bearer error=\"insufficient_scope\", scope=\"{READ_SCOPE}\", resource_metadata=\"{}\"",
            config.metadata_url
        ),
    );
    response
}

fn set_challenge(response: &mut Response, value: String) {
    // La URL de metadatos y el scope son valores de configuración ya validados.
    if let Ok(value) = HeaderValue::from_str(&value) {
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, value);
    }
}

fn rejected(code: &str, message: &str) -> Response {
    (StatusCode::FORBIDDEN, Json(error_body(code, message))).into_response()
}

fn error_body(code: &str, message: &str) -> ApiErrorResponse {
    ApiErrorResponse {
        code: code.into(),
        message: message.into(),
        errors: None,
    }
}

/// Rutas públicas de metadatos: el cliente las consulta antes de tener token.
pub(crate) fn metadata_router(config: &McpConfig, authorization_server: &str) -> Router {
    let document = Arc::new(json!({
        "resource": config.resource,
        "authorization_servers": [authorization_server],
        "scopes_supported": [READ_SCOPE],
        "bearer_methods_supported": ["header"],
    }));
    let handler = move || {
        let document = Arc::clone(&document);
        async move { Json(document.as_ref().clone()) }
    };
    Router::new()
        .route(&format!("{METADATA_PATH}{PATH}"), get(handler.clone()))
        .route(METADATA_PATH, get(handler))
}
