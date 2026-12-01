# Componentes: declarar en `main`, usar en `build_app`

El `main` declara qué infraestructura usa el servicio y `build_app` recibe solo eso, ya construido. Si un servicio necesita algo que el `main` no ha declarado, **no compila**. Nada de esto se comprueba por petición: todo se resuelve al arrancar.

| Declaración | Variables que exige | En `build_app` | Qué hace además `run` |
|---|---|---|---|
| `.database()` | `DATABASE_URL` (y opcionales `DATABASE_POOL_MAX_SIZE`, `DATABASE_POOL_TIMEOUT_SECONDS`) | `resources.pool()` → `Pool` | Comprueba la conexión antes de servir, añade `SELECT 1` a `/health/ready`, registra las métricas del pool (fuera de Lambda) y lo cierra al parar |
| `.cursors()` | `CURSOR_HMAC_KEY` | `resources.cursor_signer()` → `CursorSigner` | — |
| `.auth()` | `AUTH_PROVIDER` y las del provider | `resources.auth_service(resolver).await?` → `AuthService<U>` | — |
| `.mcp()` (feature `mcp`, después de `.auth()`) | `MCP_RESOURCE_URL` | `resources.mcp(resolver, tools).await?` → `McpServer<U>`, que se monta con `Application::with_mcp` | Sirve `/mcp` y los metadatos OAuth del recurso; ver [`guides::mcp`](crate::guides::mcp) |

Lo no declarado no existe: no se leen sus variables ni se conecta a nada. Sin `.database()`, `/health/ready` responde `200` porque no hay dependencias que comprobar.

## Uso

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

/// Lo que declara el `main`; la firma de `build_app` debe coincidir.
type AppResources = Resources<Database, Cursors, Auth>;

async fn build_app(resources: AppResources) -> anyhow::Result<Application> {
    let pool = resources.pool();            // sin Result: `run` ya lo validó
    let signer = resources.cursor_signer();
    let auth = resources.auth_service(Resolver).await?;
    # let _ = (pool, signer, auth);
    // Repositorios con `pool`, routers con `signer` y `auth` en su estado…
    Ok(Application::new(Router::new().route("/", get(|| async {})), OpenApi::default()))
}

#[tokio::main]
async fn main() -> Result<(), wx_api::Error> {
    wx_api::run(Components::new().database().cursors().auth(), build_app).await
}
```

Un servicio sin base de datos, cursores ni autenticación:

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

Antes de llamar a `build_app`, `run` valida la configuración de todos los componentes declarados: un error de configuración detiene el arranque antes de ejecutar código de la aplicación y antes de conectar. Al arrancar registra los componentes (`components="database,cursors,auth"`) y un `WARN` por cada uno declarado que `build_app` no pidió: el compilador no puede detectar lo declarado y no usado, y ese componente exige sus variables (y, en el caso de la base de datos, conecta) sin necesidad.

## Configuración desde código

Cada componente se puede configurar sin variables de entorno, por ejemplo con secretos leídos al arrancar de AWS Secrets Manager o SSM. La variante `_with` declara el mismo componente, así que `build_app` no cambia:

| Declaración | Recibe | No lee |
|---|---|---|
| `.database_with(config)` | [`DatabaseConfig`](crate::database::DatabaseConfig): URL y, opcionalmente, `max_connections` y `pool_timeout` | `DATABASE_URL`, `DATABASE_POOL_*` |
| `.cursors_with(signer)` | [`CursorSigner`](crate::pagination::CursorSigner) (`from_key` o `from_base64`) | `CURSOR_HMAC_KEY` |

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
    // SDK de AWS, Vault… Los errores propios del arranque van en `Error::Application`.
    let secrets = read_secrets().await.map_err(wx_api::Error::Application)?;
    let components = Components::new()
        .database_with(DatabaseConfig::new(secrets.database_url).max_connections(5))
        .cursors_with(CursorSigner::from_base64(&secrets.cursor_key)?);
    wx_api::run(components, build_app).await
}
```

Reglas:

- **Lo explícito no se mezcla con el entorno.** Un valor no indicado en `DatabaseConfig` toma el predeterminado de la biblioteca (20 conexiones con HTTP, 2 con Lambda, 5 s de espera), no la variable de entorno. Si se quiere que un valor siga siendo operable por entorno, leerlo en el `main` y pasarlo.
- **Se valida igual.** La URL (con `sslmode`), los rangos y la clave siguen las mismas reglas que las variables, y un error detiene el arranque antes de `build_app`. `Debug` de `DatabaseConfig` y `CursorSigner` no muestra secretos.
- **Nunca `std::env::set_var`.** Es `unsafe` en Rust 2024 y no es seguro en cuanto hay hilos (Tokio ya los ha creado en `main`). `tests/architecture.rs` lo rechaza en la aplicación de referencia.
- **La autenticación desde código no se declara.** Sin `.auth()`, `build_app` construye el provider (`JwtProvider::new(config)` o uno propio) con `AuthService::new`; ver [`guides::authentication`](crate::guides::authentication).
- Los límites HTTP (`REQUEST_TIMEOUT_SECONDS`, `CORS_ALLOWED_ORIGINS`, `PORT`) y los logs se configuran solo por entorno: son decisiones de despliegue, no secretos.

## Capas de `tracing`

`run` instala el subscriber global con los logs del core. `Components::tracing_layer(layer)` añade capas al mismo subscriber, en cualquier punto de la declaración y tantas veces como haga falta: enviar errores a Sentry, exportar trazas con `tracing-opentelemetry`, etc.

```rust,no_run
use wx_api::tracing_subscriber::{Layer, filter::LevelFilter, layer::Identity};
# async fn build_app(_: wx_api::components::Resources<wx_api::components::Database>) -> anyhow::Result<wx_api::Application> { todo!() }

# async fn start() -> Result<(), wx_api::Error> {
let errors = Identity::new().with_filter(LevelFilter::ERROR); // p. ej., sentry_tracing::layer()
wx_api::run(wx_api::Components::new().database().tracing_layer(errors), build_app).await
# }
```

- La capa implementa `Layer<Registry>` de [`wx_api::tracing_subscriber`](crate::tracing_subscriber); el crate de la capa debe usar la misma versión (ver «Dependencias de la API pública» en [`guides::application_structure`](crate::guides::application_structure)).
- `RUST_LOG` filtra para todas las capas; cada una puede añadir su propio filtro con `with_filter`. Los logs del core mantienen su formato y sus campos.
- Las capas ven los mismos spans y eventos que los logs, con las mismas reglas: nada de cabeceras, tokens, cuerpos ni datos personales.
- No instalar otro subscriber global (`set_global_default`, `.init()`): sustituiría los logs del core.

## La autenticación va en el estado del router

[`CurrentUser`](crate::auth::CurrentUser) y [`OptionalUser`](crate::auth::OptionalUser) toman el [`AuthService`](crate::auth::AuthService) del estado del router (`AuthService<U>: FromRef<S>`), no de las extensiones de la petición. Cada módulo con rutas protegidas recibe el servicio en su función `router` y lo guarda en su estado junto a sus casos de uso:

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

`#[derive(FromRef)]` de Axum no admite estados genéricos (`State<R>`), por eso los `impl` se escriben a mano. Cada extracción solo copia punteros. La referencia real está en `src/modules/users/router.rs` de la aplicación de ejemplo.

En pruebas, [`auth::testing`](crate::auth::testing) (feature `test-util`) da servicios sin provider real: `anonymous()`, `authenticated(user)` y `unlinked()`.

## Errores de compilación

Los mensajes de genéricos son largos; estos son los casos y su causa. Cada uno va con su versión corregida, que se compila en los tests de documentación: así un cambio futuro que rompa la garantía, o que haga fallar el ejemplo por otro motivo, se detecta.

**`build_app` necesita algo que el `main` no declara.** `error[E0631]: type mismatch in function arguments`, con `expected function signature fn(Resources<_, _, ()>)` y `found ... fn(Resources<_, _, Auth>)`: el `()` señala lo que falta en `Components`.

```rust,compile_fail,E0631
use wx_api::{Application, components::{Auth, Components, Cursors, Database, Resources}};

async fn build_app(_resources: Resources<Database, Cursors, Auth>) -> anyhow::Result<Application> {
    unimplemented!()
}

async fn start() -> Result<(), wx_api::Error> {
    wx_api::run(Components::new().database().cursors(), build_app).await // falta .auth()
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

**`build_app` usa algo que no tiene.** `error[E0599]: no method named cursor_signer found for struct Resources<Database>`, con la nota `the method was found for Resources<D, Cursors, A>`. Añadirlo a la firma de `build_app` y a `Components`.

```rust,compile_fail,E0599
use wx_api::components::{Database, Resources};

fn signer(resources: Resources<Database>) {
    let _signer = resources.cursor_signer(); // `Cursors` no está declarado
}
```

```rust
use wx_api::components::{Cursors, Database, Resources};

fn signer(resources: Resources<Database, Cursors>) {
    let _signer = resources.cursor_signer();
}
```

**Un handler usa `CurrentUser` u `OptionalUser` y su router no tiene la autenticación en el estado.**
- En un módulo con estado propio: `error[E0277]: the trait bound fn(State<UseCases>, CurrentUser<User>) -> _ {me}: Handler<_, _> is not satisfied`. El mensaje no nombra `AuthService`. Si el handler compila sin `CurrentUser`, la causa es esta: añadir el servicio al estado y su `impl FromRef`, como en la sección anterior. `#[axum::debug_handler(state = …)]` (feature `macros` de Axum, con la dependencia directa de la misma versión) da un mensaje más concreto.
- En un router sin estado: `error[E0308]: mismatched types`, `expected MethodRouter<()>, found MethodRouter<AuthService<User>>`. Falta `.with_state(auth)`.

Los dos ejemplos (el que no compila y el corregido) están en la documentación de [`CurrentUser`](crate::auth::CurrentUser).

Declarar dos veces el mismo componente (`.database().database()`) tampoco compila: `no method named database found for struct Components<Database>`.
