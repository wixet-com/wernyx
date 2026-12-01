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

// Crates cuyos tipos aparecen en la API pública. Usarlos desde aquí garantiza la misma versión
// que espera `wx_api`; subir la versión mayor de cualquiera es un cambio incompatible de
// `wx_api`. Ver `guides::application_structure`, «Dependencias de la API pública».

/// Transporte de los errores técnicos de la aplicación: [`application::ApplicationError::Internal`],
/// [`auth::UserResolver::resolve`], el cuerpo de [`database::transaction`] y `build_app`.
pub use anyhow;
/// Axum: [`Application::new`] recibe su `Router`, y los extractores ([`auth::CurrentUser`],
/// [`http::ValidatedJson`]…) implementan sus traits. `axum::http` es el crate `http` de
/// [`auth::bearer_token`].
pub use axum;
/// `Pool` de [`components::Resources::pool`] y `Transaction` de [`database::transaction`].
pub use deadpool_postgres;
/// API de OpenTelemetry usada por el core, para registrar métricas de negocio sin
/// depender de otra versión. Ver [`metrics`].
pub use opentelemetry;
/// Esquemas JSON de las tools MCP: la entrada y la salida de [`mcp::Tool`] implementan su
/// `JsonSchema`. El derive necesita además la dependencia directa, con la misma versión.
#[cfg(feature = "mcp")]
pub use schemars;
/// Cliente PostgreSQL: el error de [`database::violated_constraint`]; base de `deadpool_postgres`.
pub use tokio_postgres;
/// Subscriber de `tracing`: las capas de [`Components::tracing_layer`] implementan su
/// `Layer<Registry>`.
pub use tracing_subscriber;
/// OpenAPI: [`Application::new`] recibe su documento y [`http::ApiErrorResponse`] implementa
/// `ToSchema`. Los derives (`OpenApi`, `ToSchema`, `utoipa::path`) necesitan además la
/// dependencia directa, con la misma versión.
pub use utoipa;
/// Identificador de [`auth::AuthenticatedUser::id`].
pub use uuid;
/// `Validate`, que exigen [`http::ValidatedJson`] y [`http::ValidatedQuery`]. El derive
/// necesita además la dependencia directa, con la misma versión.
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

/// Aplicación compuesta que devuelve `build_app`: rutas con su estado ya aplicado y su
/// documento OpenAPI.
///
/// La autenticación no se añade aquí: viaja en el estado de cada router que la usa (ver
/// [`auth::CurrentUser`]), así que un handler protegido sin ella no compila.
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

    /// Sirve `server` en `/mcp`, con sus metadatos OAuth en
    /// `/.well-known/oauth-protected-resource`. Las rutas MCP pasan por las mismas capas
    /// comunes que la API y no aparecen en OpenAPI. Ver [`guides::mcp`].
    #[cfg(feature = "mcp")]
    pub fn with_mcp<U: auth::AuthenticatedUser>(mut self, server: mcp::McpServer<U>) -> Self {
        self.mcp = Some(server.into_mount());
        self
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
        // Las capas solo afectan a las rutas ya registradas: las sondas de salud quedan
        // fuera de las trazas por petición y del límite de tiempo general.
        let router =
            observability::apply_layers(router, http, meter).merge(health::liveness_router());
        match readiness {
            Some(pool) => router.merge(health::readiness_router(pool)),
            None => router,
        }
    }
}

/// Construye los componentes declarados, compone la aplicación una vez y la sirve.
///
/// Antes de llamar a `build_app` elige el runtime, valida la configuración de **todos** los
/// componentes de `components` e instala el proveedor de métricas. Con [`components::Database`]
/// comprueba además la conexión antes de servir. Sirve HTTP o atiende invocaciones de Lambda
/// según el entorno; ver [`guides::components`] y [`guides::configuration`].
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
    observability::init_tracing(&LoggingConfiguration::from_env()?, tracing_layers)?;
    let runtime = Runtime::from_env()?;
    tracing::info!(runtime = runtime.name(), "Runtime seleccionado");

    let resources = Resources::<D, C, A, M>::build(
        &Context {
            lambda: runtime.is_lambda(),
        },
        sources,
    )?;
    let http = HttpConfiguration::from_env(&runtime)?;
    // Antes de build_app: los Meter que obtenga la aplicación usan ya este proveedor.
    #[cfg(feature = "otel")]
    let metrics_provider = metrics::provider::init(runtime.is_lambda())?;
    let declared = resources.observer();
    tracing::info!(
        components = declared.names().join(","),
        "Componentes declarados"
    );

    let application = build_app(resources)
        .await
        .map_err(Error::from_application)?;
    for component in declared.unused() {
        tracing::warn!(
            component,
            "Componente declarado pero no usado por build_app"
        );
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
            // Con `otel`, se exporta al terminar cada invocación (ver `lambda`).
            #[cfg(feature = "otel")]
            let flush = metrics_provider
                .as_ref()
                .map(metrics::provider::MetricsProvider::flusher);
            #[cfg(not(feature = "otel"))]
            let flush = None;
            lambda::run(router, flush).await.map_err(Error::Runtime)?;
        }
    }

    if let Some(pool) = pool {
        pool.close();
    }
    #[cfg(feature = "otel")]
    if let Some(provider) = metrics_provider {
        provider.shutdown().await;
    }
    Ok(())
}
