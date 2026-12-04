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
use wx_api::axum::{Router, routing::get};
use utoipa::openapi::OpenApi;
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
    Ok(Application::new(Router::new().route("/", get(|| async {})), OpenApi::default()))
}

#[tokio::main]
async fn main() -> Result<(), wx_api::Error> {
    wx_api::run(Components::new().database().cursors().auth(), build_app).await
}
```

A service without database, cursors or authentication:

```rust,no_run
use wx_api::{Application, Components, Resources};
# fn routes() -> (wx_api::axum::Router, utoipa::openapi::OpenApi) { Default::default() }

async fn build_app(_resources: Resources) -> anyhow::Result<Application> {
    let (router, openapi) = routes();
    Ok(Application::new(router, openapi))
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

- The layer implements `Layer<Registry>` from [`wx_api::tracing_subscriber`](crate::tracing_subscriber); the layer's crate must use the same version (see «Public API dependencies» in [`guides::application_structure`](crate::guides::application_structure)).
- `RUST_LOG` filters for all layers; each one can add its own filter with `with_filter`. The core logs keep their format and fields.
- Layers see the same spans and events as the logs, with the same rules: no headers, tokens, bodies or personal data.
- Do not install another global subscriber (`set_global_default`, `.init()`): it would replace the core logs.

## Authentication goes in the router state

[`CurrentUser`](crate::auth::CurrentUser) and [`OptionalUser`](crate::auth::OptionalUser) take the [`AuthService`](crate::auth::AuthService) from the router state (`AuthService<U>: FromRef<S>`), not from the request extensions. Each module with protected routes receives the service in its `router` function and stores it in its state alongside its use cases:

```rust
use wx_api::axum::{Router, extract::FromRef, routing::get};
use wx_api::auth::{AuthService, CurrentUser};
# #[derive(Clone)] struct User;
# impl wx_api::auth::AuthenticatedUser for User {
#     fn id(&self) -> uuid::Uuid { uuid::Uuid::nil() }
#     fn email(&self) -> &str { "" }
# }
# #[derive(Clone)] struct UseCases;

#[derive(Clone)]
struct State {
    use_cases: UseCases,
    auth: AuthService<User>,
}

impl FromRef<State> for UseCases {
    fn from_ref(state: &State) -> Self {
        state.use_cases.clone()
    }
}

impl FromRef<State> for AuthService<User> {
    fn from_ref(state: &State) -> Self {
        state.auth.clone()
    }
}

async fn me(
    wx_api::axum::extract::State(_use_cases): wx_api::axum::extract::State<UseCases>,
    CurrentUser(_user): CurrentUser<User>,
) {}

pub fn router(use_cases: UseCases, auth: AuthService<User>) -> Router {
    Router::new()
        .route("/me", get(me))
        .with_state(State { use_cases, auth })
}
```

Axum's `#[derive(FromRef)]` does not support generic states (`State<R>`), which is why the `impl`s are written by hand. Each extraction only copies pointers. The real reference is in `src/modules/users/router.rs` of the example application.

In tests, [`auth::testing`](crate::auth::testing) (feature `test-util`) provides services without a real provider: `anonymous()`, `authenticated(user)` and `unlinked()`.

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
- In a module with its own state: `error[E0277]: the trait bound fn(State<UseCases>, CurrentUser<User>) -> _ {me}: Handler<_, _> is not satisfied`. The message does not name `AuthService`. If the handler compiles without `CurrentUser`, this is the cause: add the service to the state and its `impl FromRef`, as in the previous section. `#[axum::debug_handler(state = …)]` (Axum's `macros` feature, with a direct dependency on the same version) gives a more specific message.
- In a router without state: `error[E0308]: mismatched types`, `expected MethodRouter<()>, found MethodRouter<AuthService<User>>`. `.with_state(auth)` is missing.

Both examples (the one that does not compile and the corrected one) are in the documentation of [`CurrentUser`](crate::auth::CurrentUser).

Declaring the same component twice (`.database().database()`) does not compile either: `no method named database found for struct Components<Database>`.
