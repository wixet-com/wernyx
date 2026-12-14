# Components: declare in `main`, use in `build_app`

`main` declares which infrastructure the service uses, and `build_app` receives only that, already built. If a service needs something `main` has not declared, **it does not compile**. None of this is checked per request: everything is resolved at startup.

| Declaration | Required variables | In `build_app` | What `run` also does |
|---|---|---|---|
| `.database()` | `DATABASE_URL` (and optionally `DATABASE_POOL_MAX_SIZE`, `DATABASE_POOL_TIMEOUT_SECONDS`) | `resources.pool()` → `Pool` | Checks the connection before serving, adds `SELECT 1` to `/health/ready`, registers the pool metrics (outside Lambda) and closes it on shutdown |
| `.cursors()` | `CURSOR_HMAC_KEY` | `resources.cursor_signer()` → `CursorSigner` | — |
| `.auth()` | `AUTH_PROVIDER` and the provider's variables | `resources.auth_service(resolver).await?` → `AuthService<U>` | — |
| `.mcp()` (feature `mcp`, after `.auth()`) | `MCP_RESOURCE_URL` | `resources.mcp(resolver, tools).await?` → `McpServer<U>`, mounted with `Application::with_mcp` | Serves `/mcp` and the OAuth resource metadata; see [`guides::mcp`](crate::guides::mcp) |

What is not declared does not exist: its variables are not read and nothing is connected. Without `.database()`, `/health/ready` responds `200` because there are no dependencies to check.

## Usage

```rust,no_run
use wx_api::utoipa_axum::router::OpenApiRouter;
use wx_api::{
    Application,
    components::{Auth, Components, Cursors, Database, Resources},
};
# struct Resolver;
# #[derive(Clone)] struct User;
# impl wx_api::auth::AuthenticatedUser for User {
#     fn id(&self) -> uuid::Uuid { uuid::Uuid::nil() }
#     fn email(&self) -> &str { "" }
# }
# impl wx_api::auth::UserResolver for Resolver {
#     type User = User;
#     async fn resolve(&self, _: &wx_api::auth::AuthIdentity) -> anyhow::Result<Option<User>> { Ok(None) }
# }

/// What `main` declares; the signature of `build_app` must match.
type AppResources = Resources<Database, Cursors, Auth>;

async fn build_app(resources: AppResources) -> anyhow::Result<Application> {
    let pool = resources.pool();            // no Result: `run` already validated it
    let signer = resources.cursor_signer();
    let auth = resources.auth_service(Resolver).await?;
    # let _ = (pool, signer, auth);
    // Repositories with `pool`, routers with `signer` and `auth` in their state…
    Ok(Application::from_router(wx_api::service_info!(), OpenApiRouter::new()))
}

#[tokio::main]
async fn main() -> Result<(), wx_api::Error> {
    wx_api::run(Components::new().database().cursors().auth(), build_app).await
}
```

A service without database, cursors or authentication:

```rust,no_run
use wx_api::{Application, Components, Resources};
# fn routes() -> wx_api::utoipa_axum::router::OpenApiRouter { Default::default() }

async fn build_app(_resources: Resources) -> anyhow::Result<Application> {
    Ok(Application::from_router(wx_api::service_info!(), routes()))
}

#[tokio::main]
async fn main() -> Result<(), wx_api::Error> {
    wx_api::run(Components::new(), build_app).await
}
```

Before calling `build_app`, `run` validates the configuration of every declared component: a configuration error stops startup before any application code runs and before connecting. At startup it logs the components (`components="database,cursors,auth"`) and a `WARN` for each declared component that `build_app` did not ask for: the compiler cannot detect what is declared but unused, and that component requires its variables (and, for the database, connects) for no reason.

## Configuration from code

Each component can be configured without environment variables, for example with secrets read at startup from AWS Secrets Manager or SSM. The `_with` variant declares the same component, so `build_app` does not change:

| Declaration | Receives | Does not read |
|---|---|---|
| `.database_with(config)` | [`DatabaseConfig`](crate::database::DatabaseConfig): URL and, optionally, `max_connections` and `pool_timeout` | `DATABASE_URL`, `DATABASE_POOL_*` |
| `.cursors_with(signer)` | [`CursorSigner`](crate::pagination::CursorSigner) (`from_key` or `from_base64`) | `CURSOR_HMAC_KEY` |

```rust,no_run
use wx_api::{
    components::{Components, Cursors, Database, Resources},
    database::DatabaseConfig,
    pagination::CursorSigner,
};
# async fn build_app(_: Resources<Database, Cursors>) -> anyhow::Result<wx_api::Application> { todo!() }
# struct Secrets { database_url: String, cursor_key: String }
# async fn read_secrets() -> anyhow::Result<Secrets> { todo!() }

#[tokio::main]
async fn main() -> Result<(), wx_api::Error> {
    // AWS SDK, Vault… The application's own startup errors go in `Error::Application`.
    let secrets = read_secrets().await.map_err(wx_api::Error::Application)?;
    let components = Components::new()
        .database_with(DatabaseConfig::new(secrets.database_url).max_connections(5))
        .cursors_with(CursorSigner::from_base64(&secrets.cursor_key)?);
    wx_api::run(components, build_app).await
}
```

Rules:

- **Explicit values do not mix with the environment.** A value not set in `DatabaseConfig` takes the library default (20 connections with HTTP, 2 with Lambda, 5 s wait), not the environment variable. To keep a value operable through the environment, read it in `main` and pass it.
- **Validation is the same.** The URL (with `sslmode`), the ranges and the key follow the same rules as the variables, and an error stops startup before `build_app`. The `Debug` output of `DatabaseConfig` and `CursorSigner` does not show secrets.
- **Never `std::env::set_var`.** It is `unsafe` in Rust 2024 and is not safe once there are threads (Tokio has already created them in `main`). `tests/architecture.rs` rejects it in the reference application.
- **Authentication from code is not declared.** Without `.auth()`, `build_app` builds the provider (`JwtProvider::new(config)` or a custom one) with `AuthService::new`; see [`guides::authentication`](crate::guides::authentication).
- HTTP limits (`REQUEST_TIMEOUT_SECONDS`, `CORS_ALLOWED_ORIGINS`, `PORT`) and logs are configured only through the environment: they are deployment decisions, not secrets.

## `tracing` layers

`run` installs the global subscriber with the core logs. `Components::tracing_layer(layer)` adds layers to the same subscriber, at any point in the declaration and as many times as needed: to send errors to Sentry, for example. OpenTelemetry traces do not need their own layer: the core exports them with the `otel` feature (see [`guides::traces`](crate::guides::traces)).

```rust,no_run
use wx_api::tracing_subscriber::{Layer, filter::LevelFilter, layer::Identity};
# async fn build_app(_: wx_api::components::Resources<wx_api::components::Database>) -> anyhow::Result<wx_api::Application> { todo!() }

# async fn start() -> Result<(), wx_api::Error> {
let errors = Identity::new().with_filter(LevelFilter::ERROR); // e.g., sentry_tracing::layer()
wx_api::run(wx_api::Components::new().database().tracing_layer(errors), build_app).await
# }
```

- The layer implements `Layer<Registry>` from [`wx_api::tracing_subscriber`](crate::tracing_subscriber); the layer's crate must use the same version (see "Public API dependencies" in [`guides::application_structure`](crate::guides::application_structure)).
- `RUST_LOG` filters for all layers; each one can add its own filter with `with_filter`. The core logs keep their format and fields.
- Layers see the same spans and events as the logs, with the same rules: no headers, tokens, bodies or personal data.
- Do not install another global subscriber (`set_global_default`, `.init()`): it would replace the core logs.

## Routes and OpenAPI, declared once

Each handler declares its method, path and responses in `#[utoipa::path]`, and [`routes!`](crate::routes) registers it on an [`OpenApiRouter`](crate::utoipa_axum::router::OpenApiRouter) from that attribute: the router serves exactly what `/openapi.json` describes. There is no `.route("/path", …)` nor `#[openapi(paths(...))]` list to keep in sync.

- One `routes!` call per path, with every method of that path: `routes!(list::<R>, create::<R>)` for `GET` and `POST /items`, and another call for `/items/{id}`. Mixing paths in one call panics when the router is built, so the router tests and the startup reveal it.
- Generic handlers are written with their parameters (`features::list::handler::<R>`), unlike `utoipa_axum::routes!`.
- A nested resource writes its full path in the attribute (`/users/{id}/products`); `OpenApiRouter::nest` is not needed.
- Each module's `router` returns an `OpenApiRouter` with its state applied; `build_app` combines them with `merge` and returns [`Application::from_router`](crate::Application::from_router) with [`service_info!()`](crate::service_info): the service's `Cargo.toml` name, version and description, announced as the OpenAPI `info` and the MCP `serverInfo`.
- Each handler carries [`#[wx_api::endpoint]`](crate::endpoint) above its `#[utoipa::path]`, which derives the operation's `security`, `params`, `request_body` and `operationId` from the signature (see "Operation derived from the signature"); [`Application`](crate::Application) adds the `bearerAuth` scheme to the document when an operation requires it.

### Error responses added by the core

A handler documents only its own responses: success and business errors (`404`, a `403` of its own rules, and its `409`s with [`Conflicts<...>`](crate::http::Conflicts), see `guides::errors`). `routes!` adds to each operation the errors the core produces, inferred from what the operation declares, all with [`ApiErrorResponse`](crate::http::ApiErrorResponse) as their body:

| The operation declares | Added responses | Their `code`s |
|---|---|---|
| Anything | `500` (internal error or panic) and `503` (PostgreSQL unavailable or `REQUEST_TIMEOUT_SECONDS` exceeded) | `internal_error`; `service_unavailable`, `request_timeout` |
| `bearerAuth` security (from `CurrentUser` or `OptionalUser`, see below) | `401`, `403` (identity without a local user), and authentication unavailable in `503` | `unauthorized`; `account_not_linked`; `authentication_unavailable` |
| `request_body` | `400` (malformed JSON), `413`, `415` and `422` | `invalid_json`; `payload_too_large`; `unsupported_media_type`; `validation_error` |
| Query parameters (`params(...)`) | `400` and `422` | `invalid_query`, and `invalid_cursor` with an `after` parameter; `validation_error` |
| Path parameters (`params(...)`) | `400` | `invalid_path` |

A status the handler declares with an `ApiErrorResponse` body gets, next to the core's codes for it, those of the [`ApplicationError`](crate::application::ApplicationError) behind it: `404` `not_found`, `403` `forbidden`; a `409` gets those of its `Conflicts<...>`.

Each error response lists its `code`s as an enum: a schema per set of codes, `ApiErrorResponse_not_found` or `ApiErrorResponse_account_not_linked_or_forbidden`, that extends `ApiErrorResponse` and is shared by the operations that use it. A status the handler declares is kept as written, so a description with more information (`500` "repeating it completes the deletion") replaces the generic one. The inference relies on the handler extracting its input with [`ValidatedJson`](crate::http::ValidatedJson), [`ValidatedQuery`](crate::http::ValidatedQuery) and [`ValidatedPath`](crate::http::ValidatedPath), whose errors use that envelope; axum's `Json`, `Query` and `Path` answer some errors with plain text.

### Operation derived from the signature

What protects an operation is its extractor: [`CurrentUser`](crate::auth::CurrentUser) answers `401` without a valid credential, whatever the document says. [`#[wx_api::endpoint]`](crate::endpoint) writes the `security` of `#[utoipa::path]` from that same signature, so the document cannot claim a protection the handler does not apply, nor hide one it does:

| The handler extracts | Documented security |
|---|---|
| `CurrentUser<U>` | `bearerAuth` required |
| `OptionalUser<U>` | `bearerAuth` optional (`security((), ("bearerAuth" = []))`); an invalid credential is still `401` |
| Neither | None: the operation is public |

Writing `security(...)` by hand under the macro does not compile. The macro recognises the extractor by its type name, so it must not be hidden behind a type alias.

The input is documented the same way, from the extractors that parse and validate it:

| The handler extracts | `#[utoipa::path]` gets |
|---|---|
| [`ValidatedPath<T>`](crate::http::ValidatedPath), [`ValidatedQuery<T>`](crate::http::ValidatedQuery) | `params(T, …)`, in the order of the signature |
| [`ValidatedJson<T>`](crate::http::ValidatedJson) | `request_body = T` |

Each operation also gets a unique `operationId`, which client generators use as the method name. utoipa takes the function's name, and every handler of a module with one operation per file is called `handler`, so the macro uses the module's name instead (`features/list_products.rs` → `list_products`); other functions keep their own name. `operation_id = "..."` written by hand is kept. [`Application`](crate::Application) panics when it is built if two operations share an `operationId`, so a test that builds the application reveals it.

So the parameters and body in `/openapi.json` are the ones the handler reads, and the error responses of the previous section follow from them. Writing `params(...)` or `request_body` by hand does not compile when one of those extractors provides it; without them (a multipart body, a header), they are written by hand as usual. `T` keeps its own `#[into_params(parameter_in = Path | Query)]`.

```rust
use wx_api::http::{ValidatedJson, ValidatedPath};
use wx_api::input::IdRequest;
# #[wx_api::dto]
# #[derive(serde::Deserialize, utoipa::ToSchema, validator::Validate)]
# pub struct RenameRequest { #[validate(length(min = 1, max = 100))] name: String }

#[wx_api::endpoint]
#[utoipa::path(put, path = "/items/{id}", responses((status = 204)))]
async fn rename(
    ValidatedPath(path): ValidatedPath<IdRequest>,    // params(IdRequest)
    ValidatedJson(body): ValidatedJson<RenameRequest>, // request_body = RenameRequest
) -> wx_api::axum::http::StatusCode {
#   let _ = (path, body);
    wx_api::axum::http::StatusCode::NO_CONTENT
}
```

## Input declared once

Each input rule is written once, in `#[validate(...)]`, which enforces it. [`#[wx_api::dto]`](crate::dto), placed above the `#[derive(...)]` of a request body (`ToSchema`) or of path/query parameters (`IntoParams`), derives what `/openapi.json` shows from it:

```rust
use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};
use validator::Validate;
use wx_api::pagination::ListQuery;

#[wx_api::dto]
#[derive(Deserialize, ToSchema, Validate)]
pub struct ProductCreateRequest {
    // OpenAPI: minLength 1, maxLength 100, and the example written here.
    #[validate(length(min = 1, max = 100), non_control_character)]
    #[schema(example = "Keyboard")]
    pub name: String,
}

#[wx_api::dto]
#[derive(Deserialize, IntoParams, Validate)]
#[into_params(parameter_in = Query)]
pub struct ListProductsFilters {
    // OpenAPI: minimum 0, maximum 1000000.
    #[validate(range(min = 0, max = 1_000_000))]
    pub max_price: Option<u32>,
    // OpenAPI: default false, the serialized `bool::default()`.
    #[serde(default)]
    pub in_stock: bool,
}

# #[derive(Debug, Clone, PartialEq, Default, serde::Serialize, Deserialize, ToSchema)]
# pub enum ProductSort { #[default] Id }
// `limit`, `after`, `sort` and `direction` come from the core; see `guides::pagination`.
pub type ListProductsRequest = ListQuery<ProductSort, ListProductsFilters>;
```

- `length` becomes `min_length`/`max_length` on strings and `min_items`/`max_items` on collections (also inside `Option`); `range` becomes `minimum`/`maximum` and their `exclusive_*` variants; `email` and `url` become `format`.
- `#[serde(default = "function")]` documents the value the function returns, and `#[serde(default)]` the type's `Default` value, so the documented default is the one applied. Optional fields have no default: their absence is `None`.
- Writing `min_length`, `max_length`, `min_items`, `max_items`, `minimum`, `maximum`, `exclusive_minimum`, `exclusive_maximum` or `default` by hand in `#[schema]`/`#[param]` does not compile: it would repeat what is enforced or document something nothing enforces. Neither does `format` when `email` or `url` provides it.
- Limits are numeric literals (utoipa only documents literals). A container `#[serde(default)]` is rejected; put it on each field.
- Validators without an OpenAPI equivalent (`custom`, `regex`, `non_control_character`) are enforced but not documented: describe them in the field's doc comment. `non_control_character` also rejects line breaks; multi-line text (a `<textarea>`) is read with [`input::trim_multiline`](crate::input::trim_multiline) (or [`trim_multiline_some`](crate::input::trim_multiline_some) in a change), which turns `\r\n` and `\r` into `\n`, and validated with `#[validate(custom(function = "wx_api::input::multiline_text"))]`, which allows line feeds and nothing else among the control characters.
- The fields of a change (`PATCH`) are `Option`s read with [`input::trim_some`](crate::input::trim_some) (strings), [`input::trim_multiline_some`](crate::input::trim_multiline_some) (multi-line strings) or [`input::non_null`](crate::input::non_null): a field left out keeps its value, and `null` is rejected, since a client sending it expects the value cleared. The macro documents those fields as optional and not nullable, in OpenAPI and, with a `JsonSchema` derive, for MCP:

```rust
# use serde::Deserialize;
# use utoipa::ToSchema;
# use validator::Validate;
/// Fields to change; a field left out keeps its value.
#[wx_api::dto]
#[derive(Deserialize, ToSchema, Validate)]
#[serde(deny_unknown_fields)]
pub struct ProductUpdateRequest {
    // OpenAPI: {"type": "string", "minLength": 1, "maxLength": 100}, not required.
    #[serde(default, deserialize_with = "wx_api::input::trim_some")]
    #[validate(length(min = 1, max = 100))]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "wx_api::input::non_null")]
    #[validate(range(max = 1_000_000))]
    pub price: Option<u32>,
}
```

## Authentication goes in the router state

[`CurrentUser`](crate::auth::CurrentUser) and [`OptionalUser`](crate::auth::OptionalUser) take the [`AuthService`](crate::auth::AuthService) from the router state (`AuthService<U>: FromRef<S>`), not from the request extensions. Each module with protected routes receives the service in its `router` function and stores it in its state alongside its use cases:

```rust
use wx_api::auth::{AuthService, CurrentUser};
use wx_api::utoipa_axum::router::OpenApiRouter;
# #[derive(Clone)] struct User;
# impl wx_api::auth::AuthenticatedUser for User {
#     fn id(&self) -> uuid::Uuid { uuid::Uuid::nil() }
#     fn email(&self) -> &str { "" }
# }
# #[derive(Clone)] struct UseCases;

#[derive(Clone, wx_api::FromRef)]
struct State {
    use_cases: UseCases,
    auth: AuthService<User>,
}

#[wx_api::endpoint]
#[utoipa::path(get, path = "/me", responses((status = 204)))]
async fn me(
    wx_api::axum::extract::State(_use_cases): wx_api::axum::extract::State<UseCases>,
    CurrentUser(_user): CurrentUser<User>,
) {}

pub fn router(use_cases: UseCases, auth: AuthService<User>) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(wx_api::routes!(me))
        .with_state(State { use_cases, auth })
}
```

[`#[derive(wx_api::FromRef)]`](crate::FromRef) writes `impl FromRef<State> for FieldType` for each field, also for generic states (`State<R>`), which Axum's own derive does not support; two fields of the same type are a compile error. Each extraction only copies pointers. The real reference is `reference/backend/src/modules/users/router.rs` in [`wernyx-starter`](https://github.com/wixet-com/wernyx-starter).

In tests, [`auth::testing`](crate::auth::testing) (feature `test-util`) provides services without a real provider: `anonymous()`, `authenticated(user)` and `unlinked()`. [`assert_user_required(router)`](crate::auth::testing::assert_user_required) checks every route of a module at once: each operation that requires a user, read from the router's OpenAPI, answers `401` and `403`; assert the returned list so a new route is not left out. A handler without `CurrentUser` is public and nothing else marks it: [`anonymous_operations(openapi)`](crate::auth::testing::anonymous_operations) lists the operations that answer without credentials (public, or with `OptionalUser`); compare it with an explicit list in one test over the whole application, so an operation opened by mistake fails that test.

## Compilation errors

Generic error messages are long; these are the cases and their cause. Each one comes with its corrected version, which is compiled in the documentation tests: that way a future change that breaks the guarantee, or that makes the example fail for another reason, is detected.

**`build_app` needs something `main` does not declare.** `error[E0631]: type mismatch in function arguments`, with `expected function signature fn(Resources<_, _, ()>)` and `found ... fn(Resources<_, _, Auth>)`: the `()` marks what is missing in `Components`.

```rust,compile_fail,E0631
use wx_api::{Application, components::{Auth, Components, Cursors, Database, Resources}};

async fn build_app(_resources: Resources<Database, Cursors, Auth>) -> anyhow::Result<Application> {
    unimplemented!()
}

async fn start() -> Result<(), wx_api::Error> {
    wx_api::run(Components::new().database().cursors(), build_app).await // missing .auth()
}
```

```rust,no_run
# use wx_api::{Application, components::{Auth, Components, Cursors, Database, Resources}};
# async fn build_app(_resources: Resources<Database, Cursors, Auth>) -> anyhow::Result<Application> {
#     unimplemented!()
# }
async fn start() -> Result<(), wx_api::Error> {
    wx_api::run(Components::new().database().cursors().auth(), build_app).await
}
```

**`build_app` uses something it does not have.** `error[E0599]: no method named cursor_signer found for struct Resources<Database>`, with the note `the method was found for Resources<D, Cursors, A>`. Add it to the signature of `build_app` and to `Components`.

```rust,compile_fail,E0599
use wx_api::components::{Database, Resources};

fn signer(resources: Resources<Database>) {
    let _signer = resources.cursor_signer(); // `Cursors` is not declared
}
```

```rust
use wx_api::components::{Cursors, Database, Resources};

fn signer(resources: Resources<Database, Cursors>) {
    let _signer = resources.cursor_signer();
}
```

**A handler uses `CurrentUser` or `OptionalUser` and its router does not have authentication in its state.**
- In a module with its own state: `error[E0277]: the trait bound fn(State<UseCases>, CurrentUser<User>) -> _ {me}: Handler<_, _> is not satisfied`. The message does not name `AuthService`. If the handler compiles without `CurrentUser`, this is the cause: add the service as a field of the state, as in the previous section. `#[axum::debug_handler(state = …)]` (Axum's `macros` feature, with a direct dependency on the same version) gives a more specific message.
- In a router without state: `error[E0308]: mismatched types`, `expected MethodRouter<()>, found MethodRouter<AuthService<User>>`. `.with_state(auth)` is missing.

Both examples (the one that does not compile and the corrected one) are in the documentation of [`CurrentUser`](crate::auth::CurrentUser).

Declaring the same component twice (`.database().database()`) does not compile either: `no method named database found for struct Components<Database>`.
