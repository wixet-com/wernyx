# Changelog

Changes in `wx-api` by version, in the [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) format. The crate follows [semantic versioning](https://semver.org/) with Cargo's rule for `0.x`: a breaking change bumps the minor version (0.1 → 0.2) and a compatible one, the patch version. What counts as breaking is in the README, "Versioning".

Each breaking entry is marked **(breaking)** and says how to migrate.

## [Unreleased]

Will be released as 0.2.0.

### Added

- License: `MIT OR Apache-2.0`, with `LICENSE-MIT` and `LICENSE-APACHE` included in the package, and the `license` and `repository` fields in `Cargo.toml`.
- Components declared in `main`: `wx_api::run(Components::new().database().cursors().auth(), build_app)`. `build_app` receives `Resources<D, C, A>` and only has the methods for what was declared (`pool()`, `cursor_signer()`, `auth_service()`); asking for one that was not declared does not compile. A service without a database does not read `DATABASE_URL` or connect, and `/health/ready` responds 200 without checking PostgreSQL. A declared component that `build_app` does not use logs a warning at startup.
- Runtime chosen at startup: `WX_RUNTIME=http|lambda` or, without it, Lambda if `AWS_LAMBDA_RUNTIME_API` exists. `WX_RUNTIME=http` is for Lambda Web Adapter.
- Generic JWT verifier, `auth::providers::jwt` (`auth-jwt` feature, `AUTH_PROVIDER=jwt`): one algorithm fixed by configuration (EdDSA, RS256 or ES256), audience in `aud` or `client_id` and expected claims.
- Amazon Cognito preset (`auth-cognito` feature, `AUTH_PROVIDER=cognito`): issuer, JWKS and RS256 derived from the user pool, with a required `AUTH_COGNITO_TOKEN_USE=access|id`.
- Custom providers: `auth::bearer_token`, `AuthIdentity::new`, `AuthProfile::new` and `AuthProfile::from_claims`, with the same validations as the bundled providers.
- `auth::testing` (`test-util` feature): authentication services for tests (`anonymous`, `authenticated`, `unlinked`).
- Re-exports of the public API crates: `wx_api::axum`, `utoipa`, `validator`, `uuid`, `deadpool_postgres` and `tokio_postgres`, as well as `opentelemetry`.
- Configuration from code: `Components::database_with(DatabaseConfig)` and `Components::cursors_with(CursorSigner)`, for example with secrets read at startup. They do not read their component's environment variables.
- `DATABASE_POOL_MAX_SIZE` (1–500) and `DATABASE_POOL_TIMEOUT_SECONDS` (1–60, 5 by default), also as `DatabaseConfig::max_connections` and `pool_timeout`.
- `Components::tracing_layer`: application `tracing` layers (Sentry, OpenTelemetry…) added to the core logs. Re-export `wx_api::tracing_subscriber`.
- Runnable examples `examples/better_auth.rs` and `examples/cognito.rs`.
- Library error types: `wx_api::Error` (startup: `Configuration`, `DatabaseUnavailable`, `AuthenticationUnavailable`, `Application`, `Runtime`), `wx_api::ConfigError` (with `setting()`, the affected variable, without its value) and `database::TransactionError` (`RetriesExhausted`, `Failed`). All `#[non_exhaustive]`.
- `database::is_referenced`: recognizes the deletion (or key change) of a row that another table still references, with an `ON DELETE RESTRICT` (23001) or `NO ACTION` (23503) FK, without knowing the constraint name, which belongs to the module that owns that table.
- `database::is_unavailable`: recognizes an unavailable PostgreSQL in the cause chain (pool exhausted or closed, connection impossible or lost, `57P01`–`57P03`, `53300`).
- Re-export `wx_api::anyhow`, the carrier for the application's technical errors.
- The "Internal error" log includes the `backtrace` field when one was captured (`RUST_LIB_BACKTRACE=1` or `RUST_BACKTRACE=1`).
- Declared MSRV: Rust 1.89 (`rust-version`).
- MCP server with OAuth authorization (`mcp` feature, `wx_api::mcp` module, `guides::mcp` guide): `Components::mcp()` (after `.auth()`, with a required `MCP_RESOURCE_URL`), `Resources::mcp(resolver, tools)` → `McpServer`, `Application::with_mcp`, and `Tool::read_only`, `Tools`, `NoInput` and `READ_SCOPE` to define tools. Serves `POST /mcp` (Streamable HTTP without sessions, protocols 2024-11-05 to 2026-07-28) and the RFC 9728 metadata at `/.well-known/oauth-protected-resource[/mcp]`. It only accepts `at+jwt` access tokens from the `.auth()` issuer with `aud` equal to `MCP_RESOURCE_URL`, the `mcp:read` scope and a user as `sub`, hydrated with the same `UserResolver`; it checks `Host` and `Origin`.
- `mcp::testing` (`mcp` and `test-util` features): `McpTestClient` tests tools through the full server, replacing only token verification.
- Core metric `mcp.server.operation.duration` (with `.mcp()`): duration of each `tools/call` by tool and outcome.
- Re-export `wx_api::schemars` (`mcp` feature), for the tools' input and output schemas.
- `Components` and `Resources` have a fourth type parameter, `M` (MCP), defaulting to `()`: `Resources<Database, Cursors, Auth>` is still valid.
- OpenTelemetry traces (`otel` feature, `guides::traces` guide): with `OTEL_TRACES_EXPORTER=otlp`, the `tracing` spans of the core and the application are exported over OTLP/HTTP. Each request's span is named `<method> <template>` (`GET /items/{id}`), has kind `server`, continues the caller's trace with the W3C `traceparent` header and is marked as an error on `5xx`. Each MCP tool call has its own `tools/call <tool>` span. In Lambda they are exported at the end of each invocation, together with the metrics. Without the variable, traces stay disabled.
- `OTEL_TRACES_EXPORTER` variable (`otlp` or `none`, `none` by default); the rest of the configuration uses the standard `OTEL_EXPORTER_OTLP_*`, `OTEL_TRACES_SAMPLER` and `OTEL_BSP_*` variables.
- `trace_id` field in the request span, and therefore in its logs, when traces are enabled.
- Re-export `wx_api::tracing_opentelemetry` (`otel` feature), to read the current span's context and propagate it in outgoing calls with the global W3C propagator that the core installs.
- Stale JWKS keys stay in use while the issuer does not respond, up to `AUTH_JWKS_MAX_STALE_SECONDS` (3600 by default, range 0–86400), also as `JwtConfig::max_stale` and `jwt::DEFAULT_MAX_STALE`. A brief JWKS outage no longer leaves tokens signed with known keys without authentication.
- `JwtProvider::spawn_key_refresh`: background task that renews the JWKS before the cache expires and ends when the provider is dropped. `run` enables it with `.auth()` on the HTTP runtime; it is not used in Lambda.

### Changed

- **(breaking)** `run` receives the components in addition to the factory, and the factory receives `Resources<D, C, A>` instead of `Resources`. Migrate: `wx_api::run(Components::new().database().cursors().auth(), build_app)` and `async fn build_app(resources: Resources<Database, Cursors, Auth>)`. The `resources.pool` and `resources.cursor_signer` fields become the methods `resources.pool()` and `resources.cursor_signer()`.
- **(breaking)** `Application::new(router, openapi)` no longer receives the `AuthService` and is no longer generic. `CurrentUser` and `OptionalUser` take the service from the router state (`AuthService<U>: FromRef<S>`) instead of an `Extension`. Migrate: pass the service to each router with protected routes and store it in its state (`.with_state(auth)` or a custom state with `impl FromRef`). Forgetting it is a compile error. See `guides::components`.
- **(breaking)** Features only add capabilities. Previously, `runtime-lambda` replaced the HTTP server at compile time; now the runtime is chosen at startup. A binary with `runtime-lambda` run outside Lambda serves HTTP.
- **(breaking)** The `auth::providers::better_auth` module becomes `auth::providers::jwt`: `BetterAuthConfig` is now `JwtConfig::better_auth(...)` and `BetterAuthProvider` is `JwtProvider`. Configuration through environment variables does not change.
- **(breaking)** `AuthIdentity` and `AuthProfile` are `#[non_exhaustive]` and are no longer built with literals: use `AuthIdentity::new` and `AuthProfile::new` / `from_claims`. `AuthProfile` no longer implements `Deserialize`.
- **(breaking)** `#[non_exhaustive]` on `ApiError`, `ApplicationError`, `PaginationError`, `Audience`, `ApiErrorResponse`, `ValidationIssue` and `CursorPage`, so that variants or fields can be added without breaking. Migrate: add `_ =>` to exhaustive `match`es on those enums. `CursorPage` is built by `PageQuery`.
- The JWKS ignores keys meant for other purposes (another `kty`, `alg` or curve, `use` other than `sig`, `key_ops` without `verify`) instead of rejecting the whole set. A malformed or weak applicable key still invalidates it.
- CORS also allows the `mcp-protocol-version`, `mcp-method` and `mcp-name` headers, and exposes `www-authenticate`.
- `401` responses include `WWW-Authenticate: Bearer` (RFC 6750).
- With the Lambda runtime, the state metrics (`http.server.active_requests` and the pool ones) are not registered.
- An expired JWKS is refreshed in the background with the HTTP runtime and `.auth()`, instead of on the first request that finds it expired. If the refresh fails, requests with a known `kid` use the stale keys (up to `AUTH_JWKS_MAX_STALE_SECONDS`) instead of responding `503`; a key that a successful refresh no longer publishes is rejected immediately. To restore the previous behaviour, `AUTH_JWKS_MAX_STALE_SECONDS=0`.
- `OTEL_SDK_DISABLED=true` also disables traces.
- **(breaking)** `run` returns `Result<(), wx_api::Error>` instead of `anyhow::Result<()>`. Migrate: `async fn main() -> Result<(), wx_api::Error>`; if `main` performs other operations with `anyhow`, wrap them with `.map_err(wx_api::Error::Application)`, or keep `anyhow::Result<()>` and use `wx_api::run(...).await?; Ok(())`. `build_app` still returns `anyhow::Result<Application>`.
- **(breaking)** Configuration constructors and validations return typed errors: `ConfigError` in `CursorSigner::from_base64`, `DatabaseConfig::create_pool`, `JwtConfig::validate`, `JwtConfig::cognito` and `JwtAlgorithm::from_str`; `wx_api::Error` in `JwtProvider::new`, `Resources::auth_service` and `database::check_connection`. Migrate: with `?` in an `anyhow::Result` function nothing needs to change; a `match` on the error uses the new variants.
- **(breaking)** `database::transaction` returns `Result<T, TransactionError>` instead of `anyhow::Result<T>`. Migrate: with `?` in the adapter nothing changes; where the result was returned directly, add `?` and `Ok(...)` or `.map_err(Into::into)`.
- **(breaking)** An internal error caused by an unavailable PostgreSQL responds `503 service_unavailable` (previously `500 internal_error`) and is logged as `WARN`. Clients may retry those responses. It also affects the hydration of `CurrentUser`/`OptionalUser` when the resolver cannot query the database.
- The logs of internal errors, `/health/ready` and the JWKS refresh no longer include PostgreSQL's `DETAIL` or `HINT`, which contain row values (`Key (email)=(…)`), nor the message of data errors (class `22`). Severity, SQLSTATE, constraint, table and column are kept.
- **(breaking)** The pool waits at most 5 s for a free connection (previously, without limit up to `REQUEST_TIMEOUT_SECONDS`) and with the Lambda runtime it has 2 connections by default instead of 20. Migrate: if the previous behaviour was needed, `DATABASE_POOL_MAX_SIZE=20` and `DATABASE_POOL_TIMEOUT_SECONDS` with the desired value.
- **(breaking)** The library's messages are now in English: logs, error texts (`Display` of `wx_api::Error`, `ConfigError`, `TransactionError`), the `message` field of HTTP responses and the MCP server's errors and descriptions. For example, "Error interno" is now "Internal error", and the `401` responds "Authentication required". Response `code`s, metric and attribute names and environment variables do not change. Migrate: clients must distinguish errors by `code`, not by `message`; review alarms, log filters and tests that compare texts.
- Code comments and the API rustdoc are in English.
- **(breaking)** The re-exported `deadpool_postgres` is 0.15 (was 0.14). Migrate: `deadpool-postgres = "0.15"` in the application's direct dependency. Cornucopia 1.0 still generates 0.14: add `[manifest.dependencies.deadpool-postgres]` with `version = "0.15.0"` and `optional = true` to `cornucopia.toml` and regenerate, so `Cargo.lock` keeps a single version.
- PostgreSQL TLS (`sslmode=require`) uses the `aws-lc-rs` crypto provider instead of `ring`, and offers the hybrid post-quantum key exchange `X25519MLKEM768` first. This is a security measure: post-quantum key exchange is now recommended to protect recorded traffic against future decryption ("harvest now, decrypt later"), and `ring` does not support it. The server must offer it too: PostgreSQL 18 with OpenSSL 3.5 or later and `X25519MLKEM768` in `ssl_groups`, which is not the default. Building now always needs a C compiler (`aws-lc-sys`); before, only with the `auth-*` or `otel` features. See `docs/decisions/0004-aws-lc-rs-tls-provider.md`.
- Dependencies updated to their latest versions, including `tower-http` 0.7 and `base64` 0.23 (internal, not re-exported). The minimum `schemars` is 1.2.3 and `uuid` 1.29.3. `validator` stays at 0.20: `axum-valid` 0.25, its latest version, requires it.
- The guides (`wx_api::guides`), the README and the rest of the documentation are now in English.

### Removed

- **(breaking)** The `aws-gateway` provider (`auth-aws-gateway` feature, `AUTH_PROVIDER=aws-gateway`, `AUTH_AWS_API_ID`, `AUTH_AWS_ACCOUNT_ID` and the `auth::providers::aws_gateway` module). The API always verifies the token, also in Lambda: a single verification path, valid for MCP, whose `401` needs a `WWW-Authenticate` header that the API Gateway authorizer does not generate, and without the native authorizer's restriction to RSA. Migrate: build with `runtime-lambda` and the issuer feature (`auth-better-auth-jwt`, `auth-cognito` or `auth-jwt`), configure its `AUTH_PROVIDER` and its variables, and remove the JWT authorizer from the routes in API Gateway.
- **(breaking)** `wx_api::server` is no longer public (`port_from_env`, `shutdown_timeout_from_env`). `PORT` and `SHUTDOWN_TIMEOUT_SECONDS` are still read the same way.

### Security

- `jsonwebtoken` 12 for the JWT verifier (internal dependency, not re-exported): it brings `rsa` 0.10, `crypto-bigint` 0.7 and `curve25519-dalek` 5, which fix RUSTSEC-2023-0071, RUSTSEC-2026-0387 and RUSTSEC-2026-0620. `url` 2.5.9 fixes RUSTSEC-2026-0592. Applications update their `Cargo.lock` with `cargo update -p jsonwebtoken -p url`.

## [0.1.0]

First version extracted from the reference application (commit `5311f1e`): configuration and HTTP or Lambda execution, authentication with Better Auth (EdDSA) or the API Gateway authorizer, validation and HTTP errors, keyset pagination with HMAC cursors, transactions with retries, OpenTelemetry metrics (OTLP or EMF) and guides in `wx_api::guides`.
