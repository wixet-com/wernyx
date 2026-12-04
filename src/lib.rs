#![doc = include_str!("../docs/index.md")]

pub mod application;
pub mod auth;
pub mod database;
pub mod error;
pub mod guides;
pub mod http;
pub mod input;
#[cfg(feature = "mcp")]
pub mod mcp;
pub mod metrics;
pub mod observability;
pub mod pagination;

pub mod components;
mod configuration;
mod health;
#[cfg(feature = "runtime-lambda")]
mod lambda;
mod runtime;
mod server;
#[cfg(feature = "otel")]
mod telemetry;

// Crates whose types appear in the public API. Using them from here guarantees the same version
// that `wx_api` expects; bumping the major version of any of them is a breaking change in
// `wx_api`. See `guides::application_structure`, «Public API dependencies».

/// Carrier for the application's technical errors: [`application::ApplicationError::Internal`],
/// [`auth::UserResolver::resolve`], the body of [`database::transaction`] and `build_app`.
pub use anyhow;
/// Axum: [`Application::new`] takes its `Router`, and the extractors ([`auth::CurrentUser`],
/// [`http::ValidatedJson`]…) implement its traits. `axum::http` is the `http` crate used by
/// [`auth::bearer_token`].
pub use axum;
/// `Pool` of [`components::Resources::pool`] and `Transaction` of [`database::transaction`].
pub use deadpool_postgres;
/// OpenTelemetry API used by the core, for recording business metrics without
/// depending on another version. See [`metrics`].
pub use opentelemetry;
/// JSON schemas for MCP tools: the input and output of [`mcp::Tool`] implement its
/// `JsonSchema`. The derive also needs the direct dependency, with the same version.
#[cfg(feature = "mcp")]
pub use schemars;
/// PostgreSQL client: the error of [`database::violated_constraint`]; base of `deadpool_postgres`.
pub use tokio_postgres;
/// Bridge between `tracing` spans and OpenTelemetry, with the version the core exports traces
/// with: `OpenTelemetrySpanExt::context` gives the trace context of the current span, for
/// propagating it in outgoing calls. See [`guides::traces`].
#[cfg(feature = "otel")]
pub use tracing_opentelemetry;
/// `tracing` subscriber: the layers of [`Components::tracing_layer`] implement its
/// `Layer<Registry>`.
pub use tracing_subscriber;
/// OpenAPI: [`Application::new`] takes its document and [`http::ApiErrorResponse`] implements
/// `ToSchema`. The derives (`OpenApi`, `ToSchema`, `utoipa::path`) also need the
/// direct dependency, with the same version.
pub use utoipa;
/// Identifier of [`auth::AuthenticatedUser::id`].
pub use uuid;
/// `Validate`, required by [`http::ValidatedJson`] and [`http::ValidatedQuery`]. The derive
/// also needs the direct dependency, with the same version.
pub use validator;

pub use components::{Components, Resources};
pub use error::{ConfigError, Error};

use std::future::Future;

use axum::{Router, routing::get};
use deadpool_postgres::Pool;
use utoipa::openapi::OpenApi;

use self::{
    components::{Component, Context},
    configuration::{HttpConfiguration, LoggingConfiguration},
    runtime::Runtime,
};

/// Composed application returned by `build_app`: routes with their state already applied and
/// their OpenAPI document.
///
/// Authentication is not added here: it travels in the state of each router that uses it (see
/// [`auth::CurrentUser`]), so a protected handler without it does not compile.
pub struct Application {
    router: Router,
    openapi: OpenApi,
    #[cfg(feature = "mcp")]
    mcp: Option<mcp::Mount>,
}

impl Application {
    pub fn new(router: Router, openapi: OpenApi) -> Self {
        Self {
            router,
            openapi,
            #[cfg(feature = "mcp")]
            mcp: None,
        }
    }

    /// Serves `server` at `/mcp`, with its OAuth metadata at
    /// `/.well-known/oauth-protected-resource`. MCP routes go through the same common layers
    /// as the API and do not appear in OpenAPI. See [`guides::mcp`].
    #[cfg(feature = "mcp")]
    pub fn with_mcp<U: auth::AuthenticatedUser>(mut self, server: mcp::McpServer<U>) -> Self {
        self.mcp = Some(server.into_mount());
        self
    }

    /// Build the complete HTTP router without opening a listener (e.g. for tests).
    ///
    /// Includes the common layers with their default values and `/health`. `/health/ready`
    /// is only added by [`run`], because it needs the PostgreSQL pool.
    pub fn into_router(self) -> Router {
        let meter = metrics::meter(metrics::METER_NAME);
        self.compose(&HttpConfiguration::default(), None, &meter)
    }

    fn compose(
        self,
        http: &HttpConfiguration,
        readiness: Option<Option<Pool>>,
        meter: &opentelemetry::metrics::Meter,
    ) -> Router {
        let openapi = self.openapi;
        let router = self.router.route(
            "/openapi.json",
            get(move || async move { axum::Json(openapi) }),
        );
        #[cfg(feature = "mcp")]
        let router = match self.mcp {
            Some(mount) => router.merge(mount(http.cors_origins.as_deref().unwrap_or_default())),
            None => router,
        };
        // Layers only affect routes already registered: the health probes stay outside
        // per-request traces and the general timeout.
        let router =
            observability::apply_layers(router, http, meter).merge(health::liveness_router());
        match readiness {
            Some(pool) => router.merge(health::readiness_router(pool)),
            None => router,
        }
    }
}

/// Builds the declared components, composes the application once and serves it.
///
/// Before calling `build_app` it chooses the runtime, validates the configuration of **all**
/// components in `components` and installs the metrics provider. With [`components::Database`]
/// it also checks the connection before serving. It serves HTTP or handles Lambda invocations
/// depending on the environment; see [`guides::components`] and [`guides::configuration`].
pub async fn run<D, C, A, M, F, Fut>(
    components: Components<D, C, A, M>,
    build_app: F,
) -> Result<(), Error>
where
    D: Component,
    C: Component,
    A: Component,
    M: Component,
    F: FnOnce(Resources<D, C, A, M>) -> Fut,
    Fut: Future<Output = anyhow::Result<Application>>,
{
    let (sources, tracing_layers) = components.into_parts();
    let logging = LoggingConfiguration::from_env()?;
    let runtime = Runtime::from_env()?;
    // Before the subscriber: the trace layer has to be part of it.
    #[cfg(feature = "otel")]
    let mut telemetry = telemetry::Telemetry::from_env(runtime.is_lambda())?;
    #[cfg(feature = "otel")]
    let tracing_layers = {
        let mut layers = tracing_layers;
        layers.extend(
            telemetry
                .as_ref()
                .and_then(telemetry::Telemetry::tracing_layer),
        );
        layers
    };
    observability::init_tracing(&logging, tracing_layers)?;
    tracing::info!(runtime = runtime.name(), "Runtime selected");

    let resources = Resources::<D, C, A, M>::build(
        &Context {
            lambda: runtime.is_lambda(),
        },
        sources,
    )?;
    let http = HttpConfiguration::from_env(&runtime)?;
    // Before build_app: the application's `Meter`s already use this provider.
    #[cfg(feature = "otel")]
    match &mut telemetry {
        Some(telemetry) => telemetry.start()?,
        None => tracing::info!("OpenTelemetry disabled by OTEL_SDK_DISABLED"),
    }
    let declared = resources.observer();
    tracing::info!(
        components = declared.names().join(","),
        "Declared components"
    );

    let application = build_app(resources)
        .await
        .map_err(Error::from_application)?;
    for component in declared.unused() {
        tracing::warn!(component, "Component declared but not used by build_app");
    }
    let pool = declared.database_pool();
    let meter = metrics::meter(metrics::METER_NAME);
    if let Some(pool) = &pool {
        database::check_connection(pool).await?;
        if runtime.state_metrics() {
            metrics::register_pool_metrics(&meter, pool);
        }
    }
    let router = application.compose(&http, Some(pool.clone()), &meter);

    match runtime {
        Runtime::Http(settings) => server::serve(router, settings)
            .await
            .map_err(Error::Runtime)?,
        #[cfg(feature = "runtime-lambda")]
        Runtime::Lambda => {
            // With `otel`, metrics and spans are exported at the end of each invocation (see
            // `lambda`).
            #[cfg(feature = "otel")]
            let flush = telemetry.as_ref().map(telemetry::Telemetry::flusher);
            #[cfg(not(feature = "otel"))]
            let flush = None;
            lambda::run(router, flush).await.map_err(Error::Runtime)?;
        }
    }

    if let Some(pool) = pool {
        pool.close();
    }
    #[cfg(feature = "otel")]
    if let Some(telemetry) = telemetry {
        telemetry.shutdown().await;
    }
    Ok(())
}
