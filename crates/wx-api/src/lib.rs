#![doc = include_str!("../docs/index.md")]

pub mod application;
pub mod auth;
pub mod database;
pub mod guides;
pub mod http;
pub mod input;
pub mod metrics;
pub mod observability;
pub mod pagination;

mod configuration;
mod health;
#[cfg(feature = "runtime-lambda")]
mod lambda;
#[cfg(not(feature = "runtime-lambda"))]
pub mod server;

/// API de OpenTelemetry usada por el core, para registrar métricas de negocio sin
/// depender de otra versión. Ver [`metrics`].
pub use opentelemetry;

use std::future::Future;

use axum::{Extension, Router, routing::get};
use deadpool_postgres::Pool;
use utoipa::openapi::OpenApi;

use self::{
    auth::{AuthService, UserResolver},
    configuration::{Configuration, HttpConfiguration, LoggingConfiguration},
    pagination::CursorSigner,
};

/// Resources shared by an application while composing its own modules.
pub struct Resources {
    pub pool: Pool,
    pub cursor_signer: CursorSigner,
    auth: configuration::AuthConfiguration,
}

impl Resources {
    pub async fn auth_service<R: UserResolver>(
        &self,
        resolver: R,
    ) -> anyhow::Result<AuthService<R::User>> {
        self.auth.build(resolver).await
    }
}

/// Fully composed application returned by an app-specific bootstrap factory.
pub struct Application<U: auth::AuthenticatedUser> {
    router: Router,
    openapi: OpenApi,
    auth: AuthService<U>,
}

impl<U: auth::AuthenticatedUser> Application<U> {
    pub fn new(router: Router, openapi: OpenApi, auth: AuthService<U>) -> Self {
        Self {
            router,
            openapi,
            auth,
        }
    }

    /// Build the complete HTTP router without opening a listener (e.g. for tests).
    ///
    /// Incluye las capas comunes con sus valores por defecto y `/health`. `/health/ready`
    /// solo lo añade [`run`], porque necesita el pool de PostgreSQL.
    pub fn into_router(self) -> Router {
        let meter = metrics::meter(metrics::METER_NAME);
        self.compose(&HttpConfiguration::default(), None, &meter)
    }

    fn compose(
        self,
        http: &HttpConfiguration,
        pool: Option<Pool>,
        meter: &opentelemetry::metrics::Meter,
    ) -> Router {
        let router = self
            .router
            .route(
                "/openapi.json",
                get(move || async move { axum::Json(self.openapi) }),
            )
            .layer(Extension(self.auth));
        // Las capas solo afectan a las rutas ya registradas: las sondas de salud quedan
        // fuera de las trazas por petición y del límite de tiempo general.
        let router =
            observability::apply_layers(router, http, meter).merge(health::liveness_router());
        match pool {
            Some(pool) => router.merge(health::readiness_router(pool)),
            None => router,
        }
    }
}

/// Initialize common runtime resources, compose the application once, then serve it.
pub async fn run<F, Fut, U>(build_app: F) -> anyhow::Result<()>
where
    F: FnOnce(Resources) -> Fut,
    Fut: Future<Output = anyhow::Result<Application<U>>>,
    U: auth::AuthenticatedUser,
{
    observability::init_tracing(&LoggingConfiguration::from_env()?)?;
    #[cfg(not(feature = "runtime-lambda"))]
    let port = server::port_from_env()?;
    #[cfg(not(feature = "runtime-lambda"))]
    let shutdown_timeout = server::shutdown_timeout_from_env()?;

    let configuration = Configuration::from_env()?;
    // Antes de build_app: los Meter que obtenga la aplicación usan ya este proveedor.
    #[cfg(feature = "otel")]
    let metrics_provider = metrics::provider::init()?;
    let auth = configuration.auth;
    let pool = database::create_pool(&configuration.database_url)?;
    let resources = Resources {
        pool: pool.clone(),
        cursor_signer: configuration.cursor_signer,
        auth,
    };
    let application = build_app(resources).await?;
    database::check_connection(&pool).await?;
    let meter = metrics::meter(metrics::METER_NAME);
    metrics::register_pool_metrics(&meter, &pool);
    let router = application.compose(&configuration.http, Some(pool.clone()), &meter);

    #[cfg(feature = "runtime-lambda")]
    {
        // Con `otel`, se exporta al terminar cada invocación (ver `lambda`).
        #[cfg(feature = "otel")]
        let flush = metrics_provider
            .as_ref()
            .map(metrics::provider::MetricsProvider::flusher);
        #[cfg(not(feature = "otel"))]
        let flush = None;
        lambda::run(router, flush).await?;
    }
    #[cfg(not(feature = "runtime-lambda"))]
    server::serve(router, port, shutdown_timeout).await?;

    pool.close();
    #[cfg(feature = "otel")]
    if let Some(provider) = metrics_provider {
        provider.shutdown().await;
    }
    Ok(())
}
