//! Servidor MCP con autorización OAuth (feature `mcp`).
//!
//! La aplicación solo define [`Tool`]s: funciones que reciben el usuario local y una entrada
//! validada, y llaman a un caso de uso. `wx_api` se encarga del resto, con reglas fijas:
//!
//! - Transporte Streamable HTTP sin sesiones en `/mcp` (válido en Lambda), con respuestas
//!   JSON.
//! - Metadatos del recurso protegido (RFC 9728) y `WWW-Authenticate` para que el cliente
//!   descubra el servidor de autorización e inicie el login.
//! - Solo access tokens OAuth del emisor de `.auth()` emitidos para `MCP_RESOURCE_URL`
//!   (`aud`, `typ: at+jwt`), con el scope [`READ_SCOPE`] y un usuario como `sub`.
//! - El usuario se hidrata con el mismo `UserResolver` que la API: nunca sale de los
//!   argumentos.
//! - `Host` del recurso y `Origin` ausente o incluido en `CORS_ALLOWED_ORIGINS`.
//! - Entrada sin campos desconocidos y validada con `validator`, y errores con los mismos
//!   códigos que la API.
//!
//! ```no_run
//! use std::sync::Arc;
//! use wx_api::{
//!     application::ApplicationError,
//!     components::{Auth, Mcp, Resources},
//!     mcp::{NoInput, Tool, Tools},
//! };
//! # #[derive(Clone, serde::Serialize, schemars::JsonSchema)]
//! # struct User { id: uuid::Uuid, email: String }
//! # impl wx_api::auth::AuthenticatedUser for User {
//! #     fn id(&self) -> uuid::Uuid { self.id }
//! #     fn email(&self) -> &str { &self.email }
//! # }
//! # #[derive(Clone)] struct Resolver;
//! # impl wx_api::auth::UserResolver for Resolver {
//! #     type User = User;
//! #     async fn resolve(&self, _: &wx_api::auth::AuthIdentity) -> anyhow::Result<Option<User>> { Ok(None) }
//! # }
//! # #[derive(Clone)] struct UseCases;
//! # impl UseCases { fn me(&self, user: User) -> User { user } }
//!
//! /// Cada tool llama a un caso de uso, como un handler HTTP.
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
//! ) -> anyhow::Result<wx_api::Application> {
//!     let tools = Tools::new().tool(Tool::read_only(
//!         "whoami",
//!         "Devuelve el usuario autenticado",
//!         UseCases,
//!         whoami,
//!     ));
//!     let mcp = resources.mcp(Resolver, tools).await?;
//!     # let (router, openapi) = (wx_api::axum::Router::new(), Default::default());
//!     Ok(wx_api::Application::new(router, openapi).with_mcp(mcp))
//! }
//! ```
//!
//! Ver [`guides::mcp`](crate::guides::mcp): modelo de amenazas, diseño de tools y
//! configuración del servidor de autorización.

// Sin `auth-jwt` no hay verificador de tokens: el servidor solo se construye en pruebas.
#![cfg_attr(
    not(any(feature = "auth-jwt", feature = "test-util")),
    allow(dead_code)
)]

mod authorization;
mod config;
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
pub use tools::{NoInput, READ_SCOPE, Tool, Tools};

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

/// Tamaño máximo del cuerpo de una petición MCP: los argumentos de una tool son pequeños.
const MAX_REQUEST_BODY_BYTES: usize = 1024 * 1024;

/// Servidor MCP listo para [`Application::with_mcp`](crate::Application::with_mcp).
///
/// Se obtiene con [`Resources::mcp`](crate::Resources::mcp) o, en pruebas, con
/// [`testing`].
pub struct McpServer<U: AuthenticatedUser> {
    config: Arc<McpConfig>,
    authorization_server: String,
    verifier: Arc<dyn TokenVerifier>,
    resolver: Arc<dyn ResolverAdapter<U>>,
    registry: Registry<U>,
    identity: ServerIdentity,
}

/// Rutas MCP pendientes de los orígenes permitidos, que se conocen al componer.
pub(crate) type Mount = Box<dyn FnOnce(&[HeaderValue]) -> Router + Send>;

impl<U: AuthenticatedUser> McpServer<U> {
    /// Nombre y versión que el servidor anuncia a los clientes (por defecto, los de
    /// `wx-api`). Por ejemplo, `named(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"))`.
    pub fn named(mut self, name: impl Into<String>, version: impl Into<String>) -> Self {
        self.identity.name = name.into();
        self.identity.version = version.into();
        self
    }

    /// Indicaciones para el modelo sobre cómo usar las tools en conjunto. No sustituye a la
    /// descripción de cada tool.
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
            // `Mcp::build` ya comprobó que `AUTH_AUDIENCE` es distinta del recurso.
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
        let handler = Handler::new(self.registry, self.identity);
        // Sin sesiones ni SSE: cada POST es independiente y recibe una respuesta JSON, como
        // exige Lambda. `Host` y `Origin` se comprueban antes, en la autorización.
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
            ))
    }
}
