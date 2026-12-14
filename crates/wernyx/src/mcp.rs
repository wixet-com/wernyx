//! MCP server with OAuth authorization (feature `mcp`).
//!
//! The application only defines [`Tool`]s: functions that receive the local user and validated
//! input, and call a use case. `wernyx` handles the rest, with fixed rules:
//!
//! - Sessionless Streamable HTTP transport at `/mcp` (valid on Lambda), with JSON
//!   responses.
//! - Protected resource metadata (RFC 9728) and `WWW-Authenticate` so the client discovers the
//!   authorization server and starts the login.
//! - Only OAuth access tokens from the `.auth()` issuer, issued for `MCP_RESOURCE_URL`
//!   (`aud`, `typ: at+jwt`), with the [`READ_SCOPE`] scope and a user as `sub`. Write tools
//!   ([`Tool::write`]) also need [`WRITE_SCOPE`].
//! - The user is hydrated with the same `UserResolver` as the API: it never comes from the
//!   arguments.
//! - Resource `Host` and `Origin` either absent or included in `CORS_ALLOWED_ORIGINS`.
//! - Input without unknown fields and validated with `validator`, and errors with the same
//!   codes as the API.
//!
//! ```no_run
//! use std::sync::Arc;
//! use wernyx::{
//!     application::ApplicationError,
//!     components::{Auth, Mcp, Resources},
//!     mcp::{NoInput, Tool, Tools},
//! };
//! # #[derive(Clone, serde::Serialize, schemars::JsonSchema)]
//! # struct User { id: uuid::Uuid, email: String }
//! # impl wernyx::auth::AuthenticatedUser for User {
//! #     fn id(&self) -> uuid::Uuid { self.id }
//! #     fn email(&self) -> &str { &self.email }
//! # }
//! # #[derive(Clone)] struct Resolver;
//! # impl wernyx::auth::UserResolver for Resolver {
//! #     type User = User;
//! #     async fn resolve(&self, _: &wernyx::auth::AuthIdentity) -> anyhow::Result<Option<User>> { Ok(None) }
//! # }
//! # #[derive(Clone)] struct UseCases;
//! # impl UseCases { fn me(&self, user: User) -> User { user } }
//!
//! /// Each tool calls a use case, like an HTTP handler.
//! async fn whoami(
//!     use_cases: UseCases,
//!     user: Arc<User>,
//!     _input: NoInput,
//! ) -> Result<User, ApplicationError> {
//!     Ok(use_cases.me((*user).clone()))
//! }
//!
//! async fn build_app(
//!     resources: Resources<(), (), Auth, Mcp>,
//! ) -> anyhow::Result<wernyx::Application> {
//!     let tools = Tools::new().tool(Tool::read_only(
//!         "whoami",
//!         "Returns the authenticated user",
//!         UseCases,
//!         whoami,
//!     ));
//!     let mcp = resources.mcp(Resolver, tools).await?;
//!     # let router = wernyx::utoipa_axum::router::OpenApiRouter::new();
//!     Ok(wernyx::Application::from_router(wernyx::service_info!(), router).with_mcp(mcp))
//! }
//! ```
//!
//! See [`guides::mcp`](crate::guides::mcp): threat model, tool design and authorization
//! server configuration.

// Without `auth-jwt` there is no token verifier: the server is only built in tests.
#![cfg_attr(
    not(any(feature = "auth-jwt", feature = "test-util")),
    allow(dead_code)
)]

mod authorization;
mod config;
mod endpoints;
mod handler;
mod metrics;
#[cfg(feature = "test-util")]
pub mod testing;
mod tools;

use std::sync::Arc;

use axum::{Router, http::HeaderValue};
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::never::NeverSessionManager,
};

#[cfg(feature = "auth-jwt")]
pub(crate) use authorization::VerifiedToken;
pub(crate) use config::McpConfig;
pub use endpoints::Endpoints;
pub use tools::{NoInput, READ_SCOPE, Tool, Tools, WRITE_SCOPE, WriteTool};

use self::{
    authorization::{Authorization, TokenVerifier},
    handler::{Handler, ServerIdentity},
    metrics::McpMetrics,
    tools::Registry,
};
use crate::{
    auth::{AuthenticatedUser, ResolverAdapter, UserResolver},
    components::Auth,
};

/// Maximum size of an MCP request body: a tool's arguments are small.
const MAX_REQUEST_BODY_BYTES: usize = 1024 * 1024;

/// MCP server ready for [`Application::with_mcp`](crate::Application::with_mcp).
///
/// Obtained with [`Resources::mcp`](crate::Resources::mcp) or, in tests, with [`testing`].
pub struct McpServer<U: AuthenticatedUser> {
    config: Arc<McpConfig>,
    authorization_server: String,
    verifier: Arc<dyn TokenVerifier>,
    resolver: Arc<dyn ResolverAdapter<U>>,
    registry: Registry<U>,
    identity: ServerIdentity,
}

/// MCP routes pending the allowed origins, which are known at composition time.
pub(crate) type Mount = Box<dyn FnOnce(&[HeaderValue]) -> Router + Send>;

impl<U: AuthenticatedUser> McpServer<U> {
    /// The application's name and version, set by
    /// [`Application::with_mcp`](crate::Application::with_mcp).
    pub(crate) fn announcing(mut self, info: &crate::ServiceInfo) -> Self {
        self.identity.name = info.name().into();
        self.identity.version = info.version().into();
        self
    }

    /// Hints for the model on how to use the tools together. It does not replace each tool's
    /// description.
    pub fn instructions(mut self, instructions: impl Into<String>) -> Self {
        self.identity.instructions = Some(instructions.into());
        self
    }

    pub(crate) async fn from_components<R>(
        auth: &Auth,
        config: &Arc<McpConfig>,
        resolver: R,
        tools: Tools<U>,
    ) -> Result<Self, crate::Error>
    where
        R: UserResolver<User = U>,
    {
        #[cfg(feature = "auth-jwt")]
        {
            // `Mcp::build` already checked that `AUTH_AUDIENCE` differs from the resource.
            let provider = auth.jwt_provider().await?;
            let verifier = provider.resource_verifier(&config.resource);
            Self::new(
                Arc::clone(config),
                provider.issuer().to_owned(),
                Arc::new(verifier),
                Arc::new(resolver),
                tools,
                &crate::metrics::meter(crate::metrics::METER_NAME),
            )
        }
        #[cfg(not(feature = "auth-jwt"))]
        {
            let _ = (config, resolver, tools);
            match *auth.configuration() {}
        }
    }

    pub(crate) fn new(
        config: Arc<McpConfig>,
        authorization_server: String,
        verifier: Arc<dyn TokenVerifier>,
        resolver: Arc<dyn ResolverAdapter<U>>,
        tools: Tools<U>,
        meter: &opentelemetry::metrics::Meter,
    ) -> Result<Self, crate::Error> {
        let registry = tools
            .into_registry(McpMetrics::new(meter))
            .map_err(crate::Error::Application)?;
        Ok(Self {
            config,
            authorization_server,
            verifier,
            resolver,
            registry,
            identity: ServerIdentity::default(),
        })
    }

    pub(crate) fn into_mount(self) -> Mount {
        Box::new(move |allowed_origins| self.into_router(allowed_origins))
    }

    fn into_router(self, allowed_origins: &[HeaderValue]) -> Router {
        let scopes = self.registry.scopes();
        let handler = Handler::new(self.registry.clone(), self.identity);
        // No sessions or SSE: each POST is independent and gets a JSON response, as Lambda
        // requires. `Host` and `Origin` are checked earlier, in the authorization.
        let service = StreamableHttpService::new(
            move || Ok(handler.clone()),
            Arc::new(NeverSessionManager::default()),
            StreamableHttpServerConfig::default()
                .with_legacy_session_mode(false)
                .with_json_response(true)
                .with_sse_keep_alive(None)
                .disable_allowed_hosts()
                .with_max_request_body_bytes(MAX_REQUEST_BODY_BYTES),
        );
        let authorization = Authorization {
            config: Arc::clone(&self.config),
            allowed_origins: allowed_origins.into(),
            verifier: self.verifier,
            resolver: self.resolver,
            registry: self.registry,
        };
        Router::new()
            .route_service(config::PATH, service)
            .layer(axum::middleware::from_fn_with_state(
                authorization,
                authorization::authorize::<U>,
            ))
            .merge(authorization::metadata_router(
                &self.config,
                &self.authorization_server,
                scopes,
            ))
    }
}
