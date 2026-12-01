# Changelog

Cambios de `wx-api` por versión, en el formato de [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/). El crate sigue [versionado semántico](https://semver.org/lang/es/) con la regla de Cargo para `0.x`: un cambio incompatible sube la versión menor (0.1 → 0.2) y uno compatible, la de parche. Qué cuenta como incompatible está en el README, «Versionado».

Cada entrada incompatible lleva **(incompatible)** y cómo migrar.

## [Sin publicar]

Se publicará como 0.2.0.

### Añadido

- Componentes declarados en el `main`: `wx_api::run(Components::new().database().cursors().auth(), build_app)`. `build_app` recibe `Resources<D, C, A>` y solo tiene los métodos de lo declarado (`pool()`, `cursor_signer()`, `auth_service()`); pedir uno no declarado no compila. Un servicio sin base de datos no lee `DATABASE_URL` ni conecta, y `/health/ready` responde 200 sin comprobar PostgreSQL. Un componente declarado que `build_app` no usa genera un aviso al arrancar.
- Runtime elegido al arrancar: `WX_RUNTIME=http|lambda` o, sin ella, Lambda si existe `AWS_LAMBDA_RUNTIME_API`. `WX_RUNTIME=http` sirve para Lambda Web Adapter.
- Verificador JWT genérico, `auth::providers::jwt` (feature `auth-jwt`, `AUTH_PROVIDER=jwt`): un algoritmo fijado por configuración (EdDSA, RS256 o ES256), audiencia en `aud` o `client_id` y claims esperados.
- Preset de Amazon Cognito (feature `auth-cognito`, `AUTH_PROVIDER=cognito`): issuer, JWKS y RS256 derivados del user pool, con `AUTH_COGNITO_TOKEN_USE=access|id` obligatorio.
- Providers propios: `auth::bearer_token`, `AuthIdentity::new`, `AuthProfile::new` y `AuthProfile::from_claims`, con las mismas validaciones que los providers incluidos.
- `auth::testing` (feature `test-util`): servicios de autenticación para pruebas (`anonymous`, `authenticated`, `unlinked`).
- Reexportaciones de los crates de la API pública: `wx_api::axum`, `utoipa`, `validator`, `uuid`, `deadpool_postgres` y `tokio_postgres`, además de `opentelemetry`.
- Configuración desde código: `Components::database_with(DatabaseConfig)` y `Components::cursors_with(CursorSigner)`, por ejemplo con secretos leídos al arrancar. No leen las variables de entorno de su componente.
- `DATABASE_POOL_MAX_SIZE` (1–500) y `DATABASE_POOL_TIMEOUT_SECONDS` (1–60, 5 por defecto), también como `DatabaseConfig::max_connections` y `pool_timeout`.
- `Components::tracing_layer`: capas de `tracing` de la aplicación (Sentry, OpenTelemetry…) sumadas a los logs del core. Reexportación `wx_api::tracing_subscriber`.
- Ejemplos ejecutables `examples/better_auth.rs` y `examples/cognito.rs`.
- Errores propios de la biblioteca: `wx_api::Error` (arranque: `Configuration`, `DatabaseUnavailable`, `AuthenticationUnavailable`, `Application`, `Runtime`), `wx_api::ConfigError` (con `setting()`, la variable afectada, sin su valor) y `database::TransactionError` (`RetriesExhausted`, `Failed`). Todos `#[non_exhaustive]`.
- `database::is_referenced`: reconoce el borrado (o cambio de clave) de una fila que otra tabla sigue referenciando, con FK `ON DELETE RESTRICT` (23001) o `NO ACTION` (23503), sin conocer el nombre de la restricción, que pertenece al módulo dueño de esa tabla.
- `database::is_unavailable`: reconoce en la cadena de causas un PostgreSQL no disponible (pool agotado o cerrado, conexión imposible o perdida, `57P01`–`57P03`, `53300`).
- Reexportación `wx_api::anyhow`, el transporte de los errores técnicos de la aplicación.
- El log «Error interno» incluye el campo `backtrace` cuando se capturó (`RUST_LIB_BACKTRACE=1` o `RUST_BACKTRACE=1`).
- MSRV declarada: Rust 1.89 (`rust-version`).
- Servidor MCP con autorización OAuth (feature `mcp`, módulo `wx_api::mcp`, guía `guides::mcp`): `Components::mcp()` (después de `.auth()`, con `MCP_RESOURCE_URL` obligatoria), `Resources::mcp(resolver, tools)` → `McpServer`, `Application::with_mcp`, y `Tool::read_only`, `Tools`, `NoInput` y `READ_SCOPE` para definir tools. Sirve `POST /mcp` (Streamable HTTP sin sesiones, protocolos 2024-11-05 a 2026-07-28) y los metadatos RFC 9728 en `/.well-known/oauth-protected-resource[/mcp]`. Solo acepta access tokens `at+jwt` del emisor de `.auth()` con `aud` igual a `MCP_RESOURCE_URL`, scope `mcp:read` y un usuario como `sub`, hidratado con el mismo `UserResolver`; comprueba `Host` y `Origin`.
- `mcp::testing` (features `mcp` y `test-util`): `McpTestClient` prueba las tools a través del servidor completo sustituyendo solo la verificación del token.
- Métrica del core `mcp.server.operation.duration` (con `.mcp()`): duración de cada `tools/call` por tool y resultado.
- Reexportación `wx_api::schemars` (feature `mcp`), para los esquemas de entrada y salida de las tools.
- `Components` y `Resources` tienen un cuarto parámetro de tipo, `M` (MCP), con `()` por defecto: `Resources<Database, Cursors, Auth>` sigue siendo válido.

### Cambiado

- **(incompatible)** `run` recibe los componentes además del factory, y el factory recibe `Resources<D, C, A>` en lugar de `Resources`. Migrar: `wx_api::run(Components::new().database().cursors().auth(), build_app)` y `async fn build_app(resources: Resources<Database, Cursors, Auth>)`. Los campos `resources.pool` y `resources.cursor_signer` pasan a ser los métodos `resources.pool()` y `resources.cursor_signer()`.
- **(incompatible)** `Application::new(router, openapi)` ya no recibe el `AuthService` ni es genérica. `CurrentUser` y `OptionalUser` toman el servicio del estado del router (`AuthService<U>: FromRef<S>`) en lugar de una `Extension`. Migrar: pasar el servicio a cada router con rutas protegidas y guardarlo en su estado (`.with_state(auth)` o un estado propio con `impl FromRef`). Olvidarlo es un error de compilación. Ver `guides::components`.
- **(incompatible)** Las features solo añaden capacidades. Antes, `runtime-lambda` sustituía el servidor HTTP al compilar; ahora el runtime se elige al arrancar. Un binario con `runtime-lambda` ejecutado fuera de Lambda sirve HTTP.
- **(incompatible)** El módulo `auth::providers::better_auth` pasa a ser `auth::providers::jwt`: `BetterAuthConfig` es ahora `JwtConfig::better_auth(...)` y `BetterAuthProvider` es `JwtProvider`. La configuración por variables de entorno no cambia.
- **(incompatible)** `AuthIdentity` y `AuthProfile` son `#[non_exhaustive]` y ya no se construyen con literales: usar `AuthIdentity::new` y `AuthProfile::new` / `from_claims`. `AuthProfile` ya no implementa `Deserialize`.
- **(incompatible)** `#[non_exhaustive]` en `ApiError`, `ApplicationError`, `PaginationError`, `Audience`, `ApiErrorResponse`, `ValidationIssue` y `CursorPage`, para poder añadir variantes o campos sin romper. Migrar: añadir `_ =>` a los `match` exhaustivos sobre esos enums y construir `AwsGatewayConfig` con `new`. `CursorPage` lo construye `PageQuery`.
- El JWKS ignora las claves para otros fines (otro `kty`, `alg` o curva, `use` distinto de `sig`, `key_ops` sin `verify`) en lugar de rechazar el conjunto completo. Una clave aplicable mal formada o débil sigue invalidándolo.
- CORS admite además las cabeceras `mcp-protocol-version`, `mcp-method` y `mcp-name`, y expone `www-authenticate`.
- Las respuestas `401` incluyen `WWW-Authenticate: Bearer` (RFC 6750).
- Con el runtime Lambda no se registran las métricas de estado (`http.server.active_requests` y las del pool).
- **(incompatible)** `run` devuelve `Result<(), wx_api::Error>` en lugar de `anyhow::Result<()>`. Migrar: `async fn main() -> Result<(), wx_api::Error>`; si el `main` hace otras operaciones con `anyhow`, envolverlas con `.map_err(wx_api::Error::Application)`, o mantener `anyhow::Result<()>` y usar `wx_api::run(...).await?; Ok(())`. `build_app` sigue devolviendo `anyhow::Result<Application>`.
- **(incompatible)** Los constructores y validaciones de configuración devuelven errores tipados: `ConfigError` en `CursorSigner::from_base64`, `DatabaseConfig::create_pool`, `JwtConfig::validate`, `JwtConfig::cognito` y `JwtAlgorithm::from_str`; `wx_api::Error` en `JwtProvider::new`, `Resources::auth_service` y `database::check_connection`. Migrar: con `?` en una función `anyhow::Result` no hay que cambiar nada; un `match` sobre el error usa las variantes nuevas.
- **(incompatible)** `database::transaction` devuelve `Result<T, TransactionError>` en lugar de `anyhow::Result<T>`. Migrar: con `?` en el adaptador no cambia nada; donde se devolvía el resultado directamente, añadir `?` y `Ok(...)` o `.map_err(Into::into)`.
- **(incompatible)** Un error interno cuya causa es PostgreSQL no disponible responde `503 service_unavailable` (antes `500 internal_error`) y se registra como `WARN`. Los clientes pueden reintentar esas respuestas. Afecta también a la hidratación de `CurrentUser`/`OptionalUser` cuando el resolver no puede consultar la base.
- Los logs de errores internos, de `/health/ready` y del refresco de JWKS ya no incluyen `DETAIL` ni `HINT` de PostgreSQL, que contienen valores de filas (`Key (email)=(…)`), ni el mensaje de los errores de datos (clase `22`). Se conservan severidad, SQLSTATE, restricción, tabla y columna.
- **(incompatible)** El pool espera como máximo 5 s por una conexión libre (antes, sin límite hasta `REQUEST_TIMEOUT_SECONDS`) y con el runtime Lambda tiene 2 conexiones por defecto en lugar de 20. Migrar: si se necesitaba el comportamiento anterior, `DATABASE_POOL_MAX_SIZE=20` y `DATABASE_POOL_TIMEOUT_SECONDS` con el valor deseado.

### Eliminado

- **(incompatible)** El provider `aws-gateway` (feature `auth-aws-gateway`, `AUTH_PROVIDER=aws-gateway`, `AUTH_AWS_API_ID`, `AUTH_AWS_ACCOUNT_ID` y el módulo `auth::providers::aws_gateway`). La API verifica siempre el token, también en Lambda: un único camino de verificación, válido para MCP, cuyo `401` necesita una cabecera `WWW-Authenticate` que el authorizer de API Gateway no genera, y sin la restricción a RSA del authorizer nativo. Migrar: compilar con `runtime-lambda` y la feature del emisor (`auth-better-auth-jwt`, `auth-cognito` o `auth-jwt`), configurar su `AUTH_PROVIDER` y sus variables, y quitar el authorizer JWT de las rutas en API Gateway.
- **(incompatible)** `wx_api::server` deja de ser público (`port_from_env`, `shutdown_timeout_from_env`). `PORT` y `SHUTDOWN_TIMEOUT_SECONDS` siguen leyéndose igual.

## [0.1.0]

Primera versión extraída de la aplicación de referencia (commit `5311f1e`): configuración y ejecución HTTP o Lambda, autenticación con Better Auth (EdDSA) o el authorizer de API Gateway, validación y errores HTTP, paginación keyset con cursores HMAC, transacciones con reintentos, métricas OpenTelemetry (OTLP o EMF) y guías en `wx_api::guides`.
