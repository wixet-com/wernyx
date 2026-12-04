//! Authorization of every request to `/mcp` and protected resource metadata (RFC 9728).
//!
//! Fixed order: `Host` and `Origin`, token (signature, issuer, audience, type and user), scope
//! and local user. Only a request that passes everything reaches rmcp, with the user hydrated in
//! its extensions.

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

/// Verified access token for the MCP resource.
pub(crate) struct VerifiedToken {
    pub identity: AuthIdentity,
    /// Values of the `scope` claim.
    pub scopes: Vec<String>,
}

pub(crate) type VerifyFuture<'a> =
    Pin<Box<dyn Future<Output = Result<VerifiedToken, ApiError>> + Send + 'a>>;

/// Verification of the resource token: `Unauthorized` if invalid,
/// `AuthenticationUnavailable` if it could not be checked.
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

/// Local user of the request, read by the tool dispatch.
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
        return rejected("host_not_allowed", "Request host not allowed");
    }
    // Native clients do not send `Origin`; a browser does, and only the origins in
    // `CORS_ALLOWED_ORIGINS` are accepted (MCP requires validating it).
    if let Some(origin) = parts.headers.get(header::ORIGIN)
        && !authorization.allowed_origins.contains(origin)
    {
        return rejected("origin_not_allowed", "Request origin not allowed");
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
        // Valid identity without a local account (e.g., without email and name for sign-up).
        Ok(None) => return ApiError::Forbidden.into_response(),
        Err(error) => return ApiError::Internal(error).into_response(),
    };
    crate::observability::record_user_id(user.id());
    parts.extensions.insert(McpUser(Arc::new(user)));
    next.run(Request::from_parts(parts, body)).await
}

/// `401` that starts the client's OAuth flow: where the metadata is and which scope to request.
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

/// `403` for a valid token without the scope: the client may request another with more permissions.
fn insufficient_scope(config: &McpConfig) -> Response {
    let mut response = (
        StatusCode::FORBIDDEN,
        Json(error_body(
            "insufficient_scope",
            "The token does not include the required permission",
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
    // The metadata URL and the scope are already validated configuration values.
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

/// Public metadata routes: the client queries them before having a token.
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
