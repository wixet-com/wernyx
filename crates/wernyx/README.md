# wernyx — the Wernyx core

Reusable library for Axum backends, the core of [Wernyx](../../README.md). It does not depend on any application's modules or generated SQL code.

## Responsibilities

- Common configuration and HTTP or Lambda execution through `run(components, build_app)`.
- Optional components declared in `main` (PostgreSQL pool, cursor signer, authentication), checked at compile time and configurable from the environment or from code.
- Structured logs with additional `tracing` layers from the application (`Components::tracing_layer`).
- OpenTelemetry metrics and traces (`otel` feature): OTLP/HTTP or CloudWatch EMF export, W3C `traceparent` propagation and per-invocation export in Lambda.
- Identity contracts, providers and hydrated-user extractors.
- Validation and HTTP errors (`503` if PostgreSQL is unavailable, logs without row data, optional backtrace), input normalizers and OpenAPI.
- Keyset pagination and HMAC cursors.

Each application provides models, use cases, concrete repositories, queries, database schema, authorization and the local user resolver. `main` declares the components it uses:

```rust,ignore
wernyx::run(Components::new().database().cursors().auth(), bootstrap::build_app).await
```

`run` returns [`wernyx::Error`](docs/errors.md), which `main` can return as is (`async fn main() -> Result<(), wernyx::Error>`). Its `build_app` receives `Resources<Database, Cursors, Auth>` and returns `anyhow::Result<Application>`; if it asks for a component that was not declared, it does not compile. `resources.auth_service(resolver).await?` builds the configured authentication service with the application's own resolver, and it is stored in the state of the protected routers. `Application::from_router(wernyx::service_info!(), router)` receives the service's name and version (from its `Cargo.toml`, the OpenAPI `info` and the MCP `serverInfo`) and the composition: an `OpenApiRouter` whose handlers were registered with `wernyx::routes!`, so each route is declared once, in its `#[utoipa::path]`; `into_router()` lets you test it without opening a listener.

Crates whose types appear in the public API are re-exported: `wernyx::axum`, `utoipa`, `validator`, `uuid`, `deadpool_postgres`, `tokio_postgres`, `opentelemetry`, `tracing_subscriber` and `anyhow`, `schemars` with the `mcp` feature and `tracing_opentelemetry` with `otel`. Axum is imported from `wernyx::axum`. utoipa, validator and schemars are also declared as direct dependencies because their derives need them, always with the same version as `wernyx`. Bumping the major version of a re-exported crate is a breaking change in `wernyx`. See [Structure and composition](docs/application-structure.md), "Public API dependencies".

## Features

The default features are empty. A service that declares `.auth()` must select a compiled provider and configure `AUTH_PROVIDER`; there is no anonymous fallback.

| Feature | Purpose |
|---|---|
| `auth-jwt` | Generic JWT/JWKS verifier: EdDSA, RS256 or ES256, one fixed by configuration |
| `auth-better-auth-jwt` | Better Auth preset (EdDSA/Ed25519); includes `auth-jwt` |
| `auth-cognito` | Amazon Cognito preset (RS256, access or ID tokens); includes `auth-jwt` |
| `runtime-lambda` | Adds the Lambda runtime; the HTTP server is still available and the runtime is chosen at startup |
| `otel` | OpenTelemetry SDK: metrics (OTLP or CloudWatch EMF) and, with `OTEL_TRACES_EXPORTER=otlp`, OTLP traces |
| `mcp` | MCP server at `/mcp` with OAuth authorization, read tools and write tools behind their own scope; requires a compiled JWT verifier |
| `test-util` | Utilities for application tests (`metrics::testing`, `auth::testing` and, with `mcp`, `mcp::testing`); only in `[dev-dependencies]` |

Features only add capabilities. `run` uses Lambda when `AWS_LAMBDA_RUNTIME_API` exists (or `WERNYX_RUNTIME=lambda`) and the HTTP server otherwise (or with `WERNYX_RUNTIME=http`). The reference application (`reference/backend` in [`wernyx-starter`](https://github.com/wixet-com/wernyx-starter)) keeps those features and forwards them to the library. To verify a JWT directly inside Lambda, combine `runtime-lambda` with the verifier feature. A custom provider implements `AuthenticationProvider` and is built in `build_app`; see the authentication guide.

## Configuration and validation

The library's canonical documentation is inside the package:

- [Components: declare in `main`, use in `build_app`](docs/components.md).
- [Configuration, features, TLS and startup](docs/configuration.md).
- [Authentication and identity](docs/authentication.md).
- [Pagination and HMAC cursors](docs/pagination.md).
- [Application structure and composition](docs/application-structure.md).
- [MCP server with OAuth](docs/mcp.md).
- [OpenTelemetry metrics](docs/metrics.md), [their export](docs/metrics-export.md) and [OpenTelemetry traces](docs/traces.md).
- [Decision log](docs/decisions/README.md): the reasons behind design decisions and the rejected alternatives.
- [Minimal compilable example](examples/minimal.rs).
- Runnable examples with [Better Auth](examples/better_auth.rs) and [Amazon Cognito](examples/cognito.rs): issuer configuration, variables, obtaining the token and the request.

The same guides appear in rustdoc, under `wernyx::guides`, next to the public types and functions. `.env` is not loaded automatically. PostgreSQL TLS is only enabled with `sslmode=require`; without that parameter or with `disable`, there is no TLS.

```sh
cargo check -p wernyx --no-default-features
cargo test -p wernyx --all-features
cargo clippy -p wernyx --all-targets --all-features -- -D warnings
cargo doc -p wernyx --all-features --no-deps --open
cargo check -p wernyx --example minimal --features auth-better-auth-jwt
```

The example shows the composition without copying entities from another application. Its resolver deliberately returns `None`; with a valid identity, `/me` returns `403` until a real local resolution is provided. OpenAPI declares `/me` and its security; `/health` and `/health/ready` are provided by the core. It does not include storage or provisioning of production accounts.

## Versioning

`wernyx` follows semantic versioning with Cargo's rule for `0.x`: a breaking change bumps the minor version (0.1 → 0.2) and a compatible one, the patch version (0.2.0 → 0.2.1). The changes in each version, with how to migrate, are in [CHANGELOG.md](CHANGELOG.md). The MSRV is the `rust-version` in `Cargo.toml` (Rust 1.89).

The contract is not only the Rust API. These are breaking:

| Contract | Example |
|---|---|
| Rust API | Removing or renaming a public item, adding a parameter, adding a variant to an enum without `#[non_exhaustive]` |
| Features | Removing a feature or changing what it enables |
| Environment variables | Renaming a variable, making it required or changing its default value |
| HTTP | Changing the error JSON, a `code` or a status code |
| Metrics | Renaming a metric or an attribute (breaks dashboards and alarms) |
| Re-exported crates | Bumping the major version (or the minor in `0.x`) of `axum`, `utoipa`, `validator`, `uuid`, `deadpool_postgres`, `tokio_postgres`, `opentelemetry`, `tracing_subscriber`, `anyhow`, `schemars` (with `mcp`) or `tracing_opentelemetry` (with `otel`) |
| MSRV | Bumping `rust-version` |

Enums and structs that may grow (errors, output DTOs, configurations) are `#[non_exhaustive]`: adding variants or fields to them is not breaking. Closed sets (`SortDirection`, `Isolation`, `CognitoTokenUse`) and extractors that are destructured (`CurrentUser(user)`, `ValidatedJson(input)`) are not.

### Checks before a release

The repository's `justfile` groups them; `just release-check wernyx` runs them all:

| Recipe | What it checks |
|---|---|
| `just authorship` | The authorship policy on the branch's commits ([CONTRIBUTING.md](../../CONTRIBUTING.md)) |
| `just check` | Formatting, clippy with and without features, tests |
| `just features` | Clippy on every feature combination of each library ([cargo-hack](https://github.com/taiki-e/cargo-hack) `--feature-powerset`): features must be additive |
| `just msrv` | Tests with the `rust-version` toolchain |
| `just docs wernyx` | Rustdoc without warnings and packaging |
| `just semver wernyx` | Public API against the latest `wernyx-v*` tag ([cargo-semver-checks](https://github.com/obi1kenobi/cargo-semver-checks)): fails if the version is not bumped enough; with no tag yet (the first release) there is nothing to compare and it passes |
| `just test-postgres` | Ignored tests against a disposable PostgreSQL 18 in Docker |
| `just deny` | Dependency advisories (RustSec) and licenses against the allow list in `deny.toml` ([cargo-deny](https://github.com/EmbarkStudios/cargo-deny)) |
| `just changelog wernyx` | The CHANGELOG has the dated section for the version in `Cargo.toml` |

Continuous integration (`.github/workflows/ci.yml`) runs on pushes to `main` and on pull requests: `check`, `features`, `msrv`, `docs`, `test-postgres` (with a PostgreSQL 18 service instead of Docker), `authorship` and `deny` (advisories and licenses). `semver` and `changelog` run with `just release-check wernyx` before tagging.

cargo-semver-checks only sees the shape of the Rust API. Changes in behaviour, environment variables, HTTP or metrics are reviewed by hand against the table above. To release:

1. Rename "Unreleased" in `crates/wernyx/CHANGELOG.md` to `[x.y.z] - YYYY-MM-DD` and check that `version` in `crates/wernyx/Cargo.toml` and `crates/wernyx-macros/Cargo.toml` matches.
2. Run `just release-check wernyx`.
3. Commit and tag with `git tag wernyx-vx.y.z`.

Each application pins the version and updates it when it wants to, reading the CHANGELOG. Until the crates are published, it takes `wernyx` and `wernyx-resource` from this repository at **one** commit: the same `rev` for both (`wernyx = { git = "https://github.com/wixet-com/wernyx", rev = "<commit>" }`, and `wernyx-resource` with that same `rev`), or, once releases are tagged, one tag for both (for example `tag = "wernyx-v0.2.0"`). With two different commits, cargo builds two copies of `wernyx` and the types of one do not match the other's.

## Documentation distribution

`docs/`, `README.md`, `CHANGELOG.md`, `examples/` and `LICENSE` are included in the Cargo package. Rustdoc embeds the guides with `include_str!`; it does not need files from an application's repository. The docs.rs metadata enables all features to document the available interfaces.

It has not been published on crates.io nor has documentation been deployed to docs.rs: applications take it from git, as above. A new application starts from the golden path in [`wernyx-starter`](https://github.com/wixet-com/wernyx-starter): its template, its reference application with every pattern, and the instructions for building an application. Each application's specific documentation must link to these guides without keeping copies. Do not log credentials, tokens, HMAC keys or full connection URLs.

## License

Licensed under the [MIT license](LICENSE).

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this work by you shall be licensed as above, without any additional terms or conditions.
