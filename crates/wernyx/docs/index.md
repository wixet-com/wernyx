# wernyx — the Wernyx core

Reusable infrastructure for Axum APIs: HTTP/Lambda startup with graceful shutdown, structured logs, OpenTelemetry metrics and traces, CORS, authentication with a hydrated local user, validation, common errors, PostgreSQL connection, health and signed pagination. The Cargo package is called `wernyx` and is imported as `wernyx`.

## Guides

- [`guides::components`]: components declared by `main` (database, cursors, authentication) and compile errors.
- [`guides::configuration`]: features, variables, TLS, observability, health, graceful shutdown and startup cycle.
- [`guides::authentication`]: identity contracts, JWT verifier (Better Auth, Cognito or generic), custom providers and security.
- [`guides::pagination`]: keyset, cursor context and HMAC.
- [`guides::errors`]: which error to return (`404`, `403`, `409`, `422`), how to detect conflicts without races, what the core does with technical errors (`500`/`503`, logs without row data, backtrace) and startup errors.
- [`guides::metrics`]: core OpenTelemetry metrics, configuration and business metrics.
- [`guides::metrics_export`]: how metrics are exported (OTLP or CloudWatch EMF), Lambda, cost and performance.
- [`guides::traces`]: OpenTelemetry traces (OTLP): core spans, propagation with `traceparent`, sampling, Lambda and data.
- [`guides::transactions`]: atomicity, decision order and `database::transaction`.
- [`guides::application_structure`]: application organization, responsibilities and composition.
- [`guides::mcp`]: MCP server with OAuth (`mcp` feature): threat model, tool design, authorization server configuration and testing.

## Composition API

[`run`] receives the [`Components`] declared by `main`, builds and validates them, and calls the application factory once. The factory receives [`Resources`] with only what was declared (using something not declared does not compile), builds its repositories and local resolver, and returns [`Application`]. The library installs tracing, the common layers ([`observability`]), `/openapi.json` and the health endpoints, checks the connection if the database was declared and runs the configured runtime. See [`guides::components`].

[`Resources::auth_service`] builds the selected provider with the application's [`auth::UserResolver`]; the service travels in the state of the routers that use [`auth::CurrentUser`] or [`auth::OptionalUser`]. With the `mcp` feature, [`Resources::mcp`] builds an MCP server with the application's tools and [`Application::with_mcp`] serves it at `/mcp`; see [`guides::mcp`]. [`Application::into_router`] lets you test the composed router without opening a listener.

The library does not include an application's own models, queries, schema management, business authorization or provisioning. Nor does it provide a universal CRUD: the optional resource conventions are in `wernyx-resource`.

## Example and local documentation

The package includes `examples/minimal.rs`: a `main`, a factory and a resolver that deliberately returns `None`. `/me` requires a local user, but returns `403` with a valid identity until that resolver is replaced with a real implementation. The example declares the operation and its security in OpenAPI; `/health` is provided by the core.

`examples/better_auth.rs` and `examples/cognito.rs` run against a real issuer. Each one documents the issuer configuration, the environment variables, how to obtain a token and the request to `/me`. Their in-memory resolver registers users on first access with `name` and `email` and links by issuer + subject. It is only an example: it does not persist and is not shared between instances.

```sh
cargo doc -p wernyx --all-features --no-deps --open
cargo check -p wernyx --example minimal --features auth-better-auth-jwt
cargo run -p wernyx --example better_auth --features auth-better-auth-jwt  # with the example's AUTH_*
cargo run -p wernyx --example cognito --features auth-cognito              # with AUTH_COGNITO_*
```

The application imports Axum from `wernyx::axum` and keeps utoipa and validator at the same version as `wernyx`, because their derives need them directly. See "Public API dependencies" in [`guides::application_structure`](crate::guides::application_structure).

There is no default provider and no automatic loading of `.env`. Features only add capabilities: the runtime (HTTP or Lambda) is chosen at startup, depending on the environment; see [`guides::configuration`](crate::guides::configuration).

The files of these guides are included in the package and embedded in rustdoc at compile time. If it is published to a docs.rs-compatible registry, the same documentation can be generated there; this package has not been published yet.
