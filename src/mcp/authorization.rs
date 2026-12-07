//! Authorization of every request to `/mcp` and protected resource metadata (RFC 9728).
//!
//! Fixed order: `Host` and `Origin`, token (signature, issuer, audience, type and user), scopes
//! and local user. Only a request that passes everything reaches rmcp, with the user and whether
//! the token allows writing in its extensions.

use std::{future::Future, pin::Pin, sync::Arc};

use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::get,
};
use serde::Deserialize;
use serde_json::json;

use super::{
    MAX_REQUEST_BODY_BYTES,
    config::{METADATA_PATH, McpConfig, PATH},
    tools::{READ_SCOPE, Registry, WRITE_SCOPE},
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

/// Local user of the request and whether its token has [`WRITE_SCOPE`], read by the tool
/// dispatch.
pub(crate) struct McpUser<U> {
    pub user: Arc<U>,
    pub can_write: bool,
}

impl<U> Clone for McpUser<U> {
    fn clone(&self) -> Self {
        Self {
            user: Arc::clone(&self.user),
            can_write: self.can_write,
        }
    }
}

pub(crate) struct Authorization<U> {
    pub config: Arc<McpConfig>,
    pub allowed_origins: Arc<[HeaderValue]>,
    pub verifier: Arc<dyn TokenVerifier>,
    pub resolver: Arc<dyn ResolverAdapter<U>>,
    /// Which tools write, and so the scopes the server requests.
    pub registry: Registry<U>,
}

impl<U> Clone for Authorization<U> {
    fn clone(&self) -> Self {
        Self {
            config: Arc::clone(&self.config),
            allowed_origins: Arc::clone(&self.allowed_origins),
            verifier: Arc::clone(&self.verifier),
            resolver: Arc::clone(&self.resolver),
            registry: self.registry.clone(),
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
    let scopes = authorization.registry.scopes();
    let token = match bearer_token(&parts) {
        Ok(Some(token)) => token,
        Ok(None) => return challenge(config, scopes, None),
        Err(_) => return challenge(config, scopes, Some("invalid_token")),
    };
    let verified = match authorization.verifier.verify(token).await {
        Ok(verified) => verified,
        Err(ApiError::AuthenticationUnavailable) => {
            return ApiError::AuthenticationUnavailable.into_response();
        }
        Err(_) => return challenge(config, scopes, Some("invalid_token")),
    };
    let granted = |wanted: &str| verified.scopes.iter().any(|scope| scope == wanted);
    if !granted(READ_SCOPE) {
        return insufficient_scope(config, scopes);
    }
    let can_write = granted(WRITE_SCOPE);
    // A write tool called without the permission gets the HTTP challenge MCP clients use to ask
    // the user for more scopes (step-up). Only these requests are read here; the tool dispatch
    // checks `can_write` again, so this is the signal for the client, not the protection.
    let body = if can_write || !scopes.contains(&WRITE_SCOPE) {
        body
    } else {
        let Ok(bytes) = to_bytes(body, MAX_REQUEST_BODY_BYTES).await else {
            return payload_too_large();
        };
        if called_tool(&bytes).is_some_and(|name| authorization.registry.writes(&name)) {
            return insufficient_scope(config, scopes);
        }
        Body::from(bytes)
    };
    let user = match authorization.resolver.resolve(&verified.identity).await {
        Ok(Some(user)) => user,
        // Valid identity without a local account (e.g., without email and name for sign-up).
        Ok(None) => return ApiError::AccountNotLinked.into_response(),
        Err(error) => return ApiError::Internal(error).into_response(),
    };
    crate::observability::record_user_id(user.id());
    parts.extensions.insert(McpUser {
        user: Arc::new(user),
        can_write,
    });
    next.run(Request::from_parts(parts, body)).await
}

/// Name of the tool a `tools/call` message invokes; `None` for anything else, which reaches rmcp
/// unchanged.
fn called_tool(body: &[u8]) -> Option<String> {
    #[derive(Deserialize)]
    struct Message {
        method: String,
        params: Option<Params>,
    }
    #[derive(Deserialize)]
    struct Params {
        name: String,
    }
    let message: Message = serde_json::from_slice(body).ok()?;
    (message.method == "tools/call").then_some(message.params?.name)
}

/// `401` that starts the client's OAuth flow: where the metadata is and which scopes to request.
fn challenge(config: &McpConfig, scopes: &[&str], error: Option<&str>) -> Response {
    let mut response = ApiError::Unauthorized.into_response();
    let error = error
        .map(|error| format!("error=\"{error}\", "))
        .unwrap_or_default();
    set_challenge(
        &mut response,
        format!(
            "Bearer {error}resource_metadata=\"{}\", scope=\"{}\"",
            config.metadata_url,
            scopes.join(" ")
        ),
    );
    response
}

/// `403` for a valid token without a scope it needs: the client may request another with the
/// scopes listed in the challenge.
fn insufficient_scope(config: &McpConfig, scopes: &[&str]) -> Response {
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
            "Bearer error=\"insufficient_scope\", scope=\"{}\", resource_metadata=\"{}\"",
            scopes.join(" "),
            config.metadata_url
        ),
    );
    response
}

/// The same answer rmcp gives to a body over [`MAX_REQUEST_BODY_BYTES`]. A body that cannot be
/// read for another reason (the client went away) gets it too: nobody reads it.
fn payload_too_large() -> Response {
    (
        StatusCode::PAYLOAD_TOO_LARGE,
        Json(error_body(
            "payload_too_large",
            "Request body exceeds the allowed size",
        )),
    )
        .into_response()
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
pub(crate) fn metadata_router(
    config: &McpConfig,
    authorization_server: &str,
    scopes: &[&str],
) -> Router {
    let document = Arc::new(json!({
        "resource": config.resource,
        "authorization_servers": [authorization_server],
        "scopes_supported": scopes,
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
