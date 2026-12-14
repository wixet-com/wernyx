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
mod openapi;
mod routing;
mod runtime;
mod server;
#[cfg(feature = "otel")]
mod telemetry;

// Crates whose types appear in the public API. Using them from here guarantees the same version
// that `wernyx` expects; bumping the major version of any of them is a breaking change in
// `wernyx`. See `guides::application_structure`, "Public API dependencies".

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
/// Router that keeps the OpenAPI document of its routes: [`Application::from_router`] takes its
/// `OpenApiRouter`, and [`routes!`] registers handlers on it from their `#[utoipa::path]`.
pub use utoipa_axum;
/// Identifier of [`auth::AuthenticatedUser::id`].
pub use uuid;
/// `Validate`, required by [`http::ValidatedJson`] and [`http::ValidatedQuery`]. The derive
/// also needs the direct dependency, with the same version.
pub use validator;

/// Declares each input rule once: `#[validate]` enforces it and the OpenAPI document shows it.
///
/// Place it above the `#[derive(...)]` of a request body (`ToSchema`) or of path/query
/// parameters (`IntoParams`). For each field it adds the `#[schema(...)]`/`#[param(...)]` items
/// that `#[validate(...)]` and `#[serde(...)]` already state:
///
/// | Declared once | Documented as |
/// |---|---|
/// | `#[validate(length(min = 1, max = 100))]` on a string | `min_length = 1, max_length = 100` |
/// | `#[validate(length(min = 1, max = 10))]` on a collection | `min_items = 1, max_items = 10` |
/// | `#[validate(length(equal = 2))]` | both bounds equal to `2` |
/// | `#[validate(range(min = 1, max = 100))]` | `minimum = 1, maximum = 100` |
/// | `#[validate(range(exclusive_min = 0, exclusive_max = 1))]` | `exclusive_minimum`, `exclusive_maximum` |
/// | `#[validate(email)]` / `#[validate(url)]` | `format = Email` / `format = Uri` |
/// | `#[serde(default = "default_limit")]` | `default` = the value `default_limit()` returns |
/// | `#[serde(default)]` on a non-`Option` field | `default` = the type's `Default` value |
/// | `#[serde(default, deserialize_with = "wernyx::input::trim_some")]`, `trim_multiline_some` or `non_null` | optional and not nullable, also in `JsonSchema` |
///
/// Validators without an OpenAPI equivalent (`custom`, `regex`, `non_control_character`…) are
/// enforced but not documented; describe them in the field's doc comment. Multi-line text uses
/// [`input::multiline_text`] instead of `non_control_character`, which rejects line breaks.
///
/// It is a compile error to write those constraints or `default` by hand in `#[schema]` or
/// `#[param]`: either they would repeat what is enforced, or they would document something
/// nothing enforces. Other items (`example`, `inline`, `value_type`, `pattern`…) stay there.
/// The limits must be numeric literals, because utoipa only documents literals. A container
/// `#[serde(default)]` is rejected; put `#[serde(default)]` on each field instead.
///
/// ```
/// use serde::Deserialize;
/// use utoipa::{IntoParams, ToSchema};
/// use validator::Validate;
///
/// #[wernyx::dto]
/// #[derive(Deserialize, ToSchema, Validate)]
/// pub struct ProductCreateRequest {
///     #[validate(length(min = 1, max = 100), non_control_character)]
///     #[schema(example = "Keyboard")]
///     pub name: String,
/// }
///
/// fn default_limit() -> u16 {
///     20
/// }
///
/// #[wernyx::dto]
/// #[derive(Deserialize, IntoParams, Validate)]
/// #[into_params(parameter_in = Query)]
/// pub struct ListRequest {
///     #[serde(default = "default_limit")]
///     #[validate(range(min = 1, max = 100))]
///     pub limit: u16,
/// }
/// ```
///
/// Repeating a constraint by hand does not compile:
///
/// ```compile_fail
/// # use serde::Deserialize;
/// # use utoipa::ToSchema;
/// # use validator::Validate;
/// #[wernyx::dto]
/// #[derive(Deserialize, ToSchema, Validate)]
/// pub struct ProductCreateRequest {
///     #[validate(length(min = 1, max = 100))]
///     #[schema(max_length = 100)] // error: `max_length` is documented from `#[validate(...)]`
///     pub name: String,
/// }
/// ```
///
/// See [`guides::components`], "Input declared once".
pub use wernyx_macros::dto;

/// Derives the OpenAPI `security`, `params` and `request_body` of a handler from its
/// signature, so the documented protection and input are the ones its extractors apply.
///
/// Place it right above the handler's `#[utoipa::path(...)]`:
///
/// | The handler extracts | `#[utoipa::path]` gets | Operation |
/// |---|---|---|
/// | [`auth::CurrentUser`] | `security(("bearerAuth" = []))` | Protected: without a valid credential, `401` |
/// | [`auth::OptionalUser`] | `security((), ("bearerAuth" = []))` | Anonymous or authenticated; an invalid credential is still `401` |
/// | Neither | nothing | Public |
///
/// Writing `security(...)` by hand under the macro does not compile: it would repeat the
/// signature, or document as protected an operation that does not extract the user (and is
/// therefore public). [`routes!`] then adds the `401`, `403` and `503` responses of
/// authentication, and [`Application`] the `bearerAuth` scheme.
///
/// The extractor is recognised by its type name (`CurrentUser`, `OptionalUser`, with or
/// without a path), so do not hide it behind a type alias.
///
/// The input comes from the same signature: each [`http::ValidatedPath<T>`] and
/// [`http::ValidatedQuery<T>`] adds `T` to `params(...)`, in order, and
/// [`http::ValidatedJson<T>`] sets `request_body = T`. Writing `params` or `request_body` by
/// hand when one of those extractors provides it does not compile; without them (a multipart
/// body, a header) they are written as usual.
///
/// A function called `handler` (one operation per file) gets its module's name as its
/// `operationId` (`features/list_products.rs` → `list_products`) instead of utoipa's default,
/// the function's name, which would repeat across operations. [`Application`] panics if two
/// operations still share one.
///
/// ```
/// use wernyx::auth::{AuthenticatedUser, CurrentUser, OptionalUser};
/// # #[derive(Clone)] struct User;
/// # impl AuthenticatedUser for User {
/// #     fn id(&self) -> uuid::Uuid { uuid::Uuid::nil() }
/// #     fn email(&self) -> &str { "" }
/// # }
///
/// #[wernyx::endpoint]
/// #[utoipa::path(get, path = "/me", responses((status = 200, body = String)))]
/// async fn me(CurrentUser(user): CurrentUser<User>) -> String {
///     user.email().to_owned()
/// }
///
/// #[wernyx::endpoint]
/// #[utoipa::path(get, path = "/greeting", responses((status = 200, body = String)))]
/// async fn greeting(OptionalUser(user): OptionalUser<User>) -> String {
///     user.map_or("Hello".to_owned(), |user| format!("Hello {}", user.email()))
/// }
/// ```
///
/// The parameters and body are not written either:
///
/// ```
/// use wernyx::http::{ValidatedJson, ValidatedPath};
/// use wernyx::input::IdRequest;
/// # #[wernyx::dto]
/// # #[derive(serde::Deserialize, utoipa::ToSchema, validator::Validate)]
/// # struct RenameRequest { #[validate(length(min = 1, max = 100))] name: String }
///
/// #[wernyx::endpoint]
/// #[utoipa::path(put, path = "/items/{id}", responses((status = 204)))]
/// async fn rename(
///     ValidatedPath(path): ValidatedPath<IdRequest>,    // params(IdRequest)
///     ValidatedJson(body): ValidatedJson<RenameRequest>, // request_body = RenameRequest
/// ) {
/// #   let _ = (path, body);
/// }
/// ```
///
/// Documenting as protected a handler that does not extract the user does not compile:
///
/// ```compile_fail
/// #[wernyx::endpoint]
/// #[utoipa::path(get, path = "/items", responses((status = 200)), security(("bearerAuth" = [])))]
/// async fn list() {} // error: `security` is derived from the handler's signature
/// ```
///
/// See [`guides::components`], "Operation derived from the signature".
pub use wernyx_macros::endpoint;

/// A listing's keyset specification from its sortable fields: the sort enum, the position the
/// cursor carries, the [`PaginationSpec`](pagination::PaginationSpec) and the query alias.
///
/// ```
/// # #[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
/// # pub struct ProductFilters { name: Option<String> }
/// # pub struct Product { id: uuid::Uuid, name: String, description: String }
/// use uuid::Uuid;
/// use wernyx::pagination::PaginationSpec;
///
/// wernyx::keyset! {
///     /// Products listed by id (the default) or by name.
///     pub ProductPagination {
///         row: Product,
///         resource: "products",
///         filters: ProductFilters,
///         id: Uuid,
///         sort: { name: String },
///     }
/// }
///
/// let row = Product { id: Uuid::from_u128(1), name: "Keyboard".into(), description: String::new() };
/// let position = ProductPagination::position(&row, &ProductSort::Name);
/// assert!(matches!(&position, ProductPosition::Name { value, id } if value == "Keyboard" && *id == row.id));
/// assert!(ProductPagination::position_matches(&position, &ProductSort::Name));
/// assert!(!ProductPagination::position_matches(&position, &ProductSort::Id));
/// assert_eq!(ProductSort::default(), ProductSort::Id);
/// let _: Option<ProductListQuery> = None; // = PageQuery<ProductPagination>
/// ```
///
/// A sortable field that the row does not have, or with another type, does not compile:
///
/// ```compile_fail
/// # #[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)] pub struct F;
/// # pub struct Product { id: uuid::Uuid, name: String }
/// wernyx::keyset! {
///     pub ProductPagination {
///         row: Product, resource: "products", filters: F, id: uuid::Uuid,
///         sort: { name: i64 }, // error: `name` is a `String`
///     }
/// }
/// ```
///
/// | Generated | What it is |
/// |---|---|
/// | `ProductSort` | `Id` (the default) and a variant per sortable field, named after it (`first_name` → `FirstName`, `"first_name"` in JSON). `ToSchema`, and `JsonSchema` with the `mcp` feature |
/// | `ProductPosition` | `Id { id }` and `<Field> { value, id }`: the last row's value and its id as tiebreaker, in the signed cursor (`{"field": "name", "value": …, "id": …}`) |
/// | `ProductPagination` | The unit struct implementing `PaginationSpec`; `position` copies the row's values and `position_matches` pairs each position with its sort |
/// | `ProductListQuery` | `PageQuery<ProductPagination>`, what the repository receives |
///
/// - The name ends in `Pagination`; the other names come from its prefix.
/// - `row` has an `id` field of the `id` type, unique and the tiebreaker of every order, and a
///   field per sortable field with the declared type (`Clone`). A missing field or another type
///   is a compile error at the field.
/// - `resource` is the `RESOURCE` that cursors are bound to, unique per listing.
/// - The SQL of each `(sort, direction)` is still written by hand, with its index: the macro
///   closes the fields, the repository selects the query with an exhaustive `match`.
///
/// See [`guides::pagination`], "Keyset specification".
pub use wernyx_macros::keyset;

/// Lends each field of a router state to the handlers: `impl FromRef<State> for FieldType`
/// per field, also for generic states, which axum's own derive does not support.
///
/// ```
/// # #[derive(Clone)] pub struct User;
/// # impl wernyx::auth::AuthenticatedUser for User {
/// #     fn id(&self) -> uuid::Uuid { uuid::Uuid::nil() }
/// #     fn email(&self) -> &str { "" }
/// # }
/// # #[derive(Clone)] pub struct UseCases<R>(R);
/// use wernyx::{auth::AuthService, axum::extract::FromRef};
///
/// /// Route state: use cases and authentication (for `CurrentUser<User>`).
/// #[derive(Clone, wernyx::FromRef)]
/// pub struct ProductsState<R> {
///     use_cases: UseCases<R>,
///     auth: AuthService<User>,
/// }
///
/// fn lends<R: Clone>(state: &ProductsState<R>) -> (UseCases<R>, AuthService<User>) {
///     (UseCases::from_ref(state), AuthService::from_ref(state))
/// }
/// ```
///
/// - Each field's type is what a handler extracts with `State<FieldType>`, or what an extractor
///   needs (`AuthService<User>` for `CurrentUser<User>`). The impl requires the field to be
///   `Clone`, not the state's type parameters.
/// - Two fields of the same type are a compile error (a handler could not tell which one it
///   extracts); `#[from_ref(skip)]` leaves a field out.
/// - `Clone` is derived separately: `Router::with_state` needs it.
///
/// See [`guides::components`], "Authentication goes in the router state".
pub use wernyx_macros::FromRef;

pub use components::{Components, Resources};
pub use error::{ConfigError, Error};
pub use openapi::ServiceInfo;

/// Used by the macros of this crate; not part of the public API.
#[doc(hidden)]
pub mod __private {
    pub use crate::routing::{complete_error_responses, operation_id};
    pub use crate::with_json_schema;
    pub use pastey::paste;
    pub use serde;
}

/// Adds `JsonSchema` to the item when wernyx has the `mcp` feature, which is when listings are
/// also tool inputs. Generated code calls it: a proc macro cannot see wernyx's features.
#[cfg(feature = "mcp")]
#[doc(hidden)]
#[macro_export]
macro_rules! with_json_schema {
    ($($item:tt)*) => {
        #[derive(::wernyx::schemars::JsonSchema)]
        #[schemars(crate = "::wernyx::schemars")]
        $($item)*
    };
}

#[cfg(not(feature = "mcp"))]
#[doc(hidden)]
#[macro_export]
macro_rules! with_json_schema {
    ($($item:tt)*) => {
        $($item)*
    };
}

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
    /// Announced again by the MCP server.
    #[cfg(feature = "mcp")]
    info: ServiceInfo,
    openapi: OpenApi,
    #[cfg(feature = "mcp")]
    mcp: Option<mcp::Mount>,
}

impl Application {
    /// Application from the modules' routers, composed with
    /// [`OpenApiRouter::merge`](utoipa_axum::router::OpenApiRouter::merge): the routes and their
    /// OpenAPI document come from the same declarations (see [`routes!`]).
    ///
    /// `info` is what the service announces about itself, usually
    /// [`service_info!()`](crate::service_info), its `Cargo.toml` package.
    pub fn from_router(info: ServiceInfo, router: utoipa_axum::router::OpenApiRouter) -> Self {
        let (router, openapi) = router.split_for_parts();
        Self::new(info, router, openapi)
    }

    /// Application from a router and its OpenAPI document, built separately.
    ///
    /// `info` replaces the document's `info`. If an operation requires `bearerAuth`, the
    /// document gets the scheme ([`http::BearerAuth`]) when it does not define it.
    ///
    /// # Panics
    ///
    /// If two operations share an `operationId`, so a test that builds the application, or its
    /// startup, reveals it.
    pub fn new(info: ServiceInfo, router: Router, mut openapi: OpenApi) -> Self {
        routing::assert_unique_operation_ids(&openapi);
        http::add_bearer_scheme_if_used(&mut openapi);
        info.apply(&mut openapi);
        Self {
            router,
            #[cfg(feature = "mcp")]
            info,
            openapi,
            #[cfg(feature = "mcp")]
            mcp: None,
        }
    }

    /// Serves `server` at `/mcp`, with its OAuth metadata at
    /// `/.well-known/oauth-protected-resource`. MCP routes go through the same common layers
    /// as the API and do not appear in OpenAPI. See [`guides::mcp`].
    #[cfg(feature = "mcp")]
    ///
    /// The server announces the application's [`ServiceInfo`] as its `serverInfo`.
    pub fn with_mcp<U: auth::AuthenticatedUser>(mut self, server: mcp::McpServer<U>) -> Self {
        self.mcp = Some(server.announcing(&self.info).into_mount());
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
        let openapi = openapi::served_document(&self.openapi);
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
