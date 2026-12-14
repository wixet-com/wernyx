# Configuration and startup

## Features

The default features are empty. Each application declares the ones it needs or forwards them from its own features. Features only **add** capabilities: none removes code or changes the behaviour of another, so enabling all of them is safe.

| Feature | Behaviour |
|---|---|
| `auth-jwt` | Generic JWT/JWKS verifier (`AUTH_PROVIDER=jwt`): EdDSA, RS256 or ES256, a single one fixed by configuration |
| `auth-better-auth-jwt` | Better Auth preset (`AUTH_PROVIDER=better-auth-jwt`, EdDSA/Ed25519). Includes `auth-jwt` |
| `auth-cognito` | Amazon Cognito preset (`AUTH_PROVIDER=cognito`, RS256). Includes `auth-jwt` |
| `runtime-lambda` | Adds the AWS Lambda runtime. The HTTP server is still compiled; which one is used is decided at startup (see [Runtime](#runtime)) |
| `otel` | OpenTelemetry SDK: OTLP/HTTP or CloudWatch EMF metric exporters (`OTEL_METRICS_EXPORTER`) and, with `OTEL_TRACES_EXPORTER=otlp`, OTLP/HTTP trace exporters; see [`guides::metrics`](crate::guides::metrics), [`guides::metrics_export`](crate::guides::metrics_export) and [`guides::traces`](crate::guides::traces). In Lambda it also exports at the end of each invocation |
| `mcp` | MCP server at `/mcp` with OAuth authorization (`.mcp()`, `MCP_RESOURCE_URL`); see [`guides::mcp`](crate::guides::mcp). Needs a compiled JWT verifier to serve requests, but does not enable one |
| `test-util` | Utilities for application tests ([`metrics::testing`](crate::metrics::testing) and, with `mcp`, [`mcp::testing`](crate::mcp::testing)). Only in `[dev-dependencies]` |

The provider is selected with `AUTH_PROVIDER`. It must be present, valid and compiled; there is no fallback. Compiling several providers does not make them be tried in turn.

## Runtime

`run` serves HTTP or handles Lambda invocations. This is decided on each startup, not at compile time:

| Environment | Runtime |
|---|---|
| `WERNYX_RUNTIME=http` | HTTP server, even if `AWS_LAMBDA_RUNTIME_API` is present |
| `WERNYX_RUNTIME=lambda` | Lambda; without `runtime-lambda` compiled, startup fails |
| `WERNYX_RUNTIME` unset and `AWS_LAMBDA_RUNTIME_API` present | Lambda; without `runtime-lambda` compiled, startup fails |
| `WERNYX_RUNTIME` unset and no `AWS_LAMBDA_RUNTIME_API` | HTTP server |

Lambda sets `AWS_LAMBDA_RUNTIME_API` in every function, and so do emulators such as `cargo lambda watch`: in normal deployments there is nothing to configure. Any other value of `WERNYX_RUNTIME` prevents startup, and choosing Lambda in a binary without that runtime never silently falls back to HTTP. Startup logs the selected runtime (`runtime` in the "Runtime selected" event).

`WERNYX_RUNTIME=http` is for [Lambda Web Adapter](https://github.com/awslabs/aws-lambda-web-adapter), which runs an HTTP server inside Lambda with `AWS_LAMBDA_RUNTIME_API` present.

What changes depending on the selected runtime:

| | HTTP | Lambda |
|---|---|---|
| `PORT`, `SHUTDOWN_TIMEOUT_SECONDS` | Validated and used | Ignored |
| State metrics (in-flight requests, pool) | Yes | No; see [`guides::metrics`](crate::guides::metrics) |
| `cloud.*` and `faas.*` attributes on metrics | No | Yes |
| Metric export | Periodic and on shutdown | Also at the end of each invocation |

A binary with `runtime-lambda` works in both places. Having both runtimes costs nothing per request: the choice is made once at startup. The HTTP server adds about 360 KB to a Lambda binary, but it never runs and uses no noticeable memory or startup time; for containers the feature can be omitted.

## Common variables

| Variable | Contract |
|---|---|
| `DATABASE_URL` | Required if `main` declares `.database()`; `postgres://` or `postgresql://` URL of the application's own database |
| `DATABASE_POOL_MAX_SIZE` | With `.database()`: maximum pool connections, range 1–500. Defaults to 20 with HTTP and 2 with Lambda (one invocation at a time per instance) |
| `DATABASE_POOL_TIMEOUT_SECONDS` | With `.database()`: maximum wait for a free connection, 5 by default, range 1–60. When exhausted, the operation fails with an internal error instead of waiting until the request limit |
| `CURSOR_HMAC_KEY` | Required if it declares `.cursors()`; 32 random bytes encoded in standard Base64, persistent and with no default value |
| `AUTH_PROVIDER` | Required if it declares `.auth()`: `better-auth-jwt`, `cognito` or `jwt` |
| `MCP_RESOURCE_URL` | Required if it declares `.mcp()`: exact, canonical public URL of `/mcp`, different from `AUTH_AUDIENCE`; see [`guides::mcp`](crate::guides::mcp) |
| `WERNYX_RUNTIME` | Optional: `http` or `lambda`. If unset, it is detected; see [Runtime](#runtime) |
| `PORT` | HTTP only: 3000 by default, integer 1–65535; an invalid value prevents startup. Lambda ignores it |
| `LOG_FORMAT` | `json` (default) or `text`; any other value prevents startup |
| `RUST_LOG` | `tracing` directives (`info` by default, e.g. `info,wernyx=debug`); invalid ones prevent startup |
| `REQUEST_TIMEOUT_SECONDS` | 30 by default, range 1–900; also applies in Lambda |
| `SHUTDOWN_TIMEOUT_SECONDS` | HTTP only: 30 by default, range 1–300. Lambda ignores it |
| `CORS_ALLOWED_ORIGINS` | Allowed browser origins, comma-separated. If unset: no CORS headers. See [CORS](#cors) |
| `OTEL_*` | Only with the `otel` feature; see [`guides::metrics`](crate::guides::metrics) and [`guides::traces`](crate::guides::traces) |

The variables of an undeclared component are not read; see [`guides::components`](crate::guides::components). With `database_with(...)` or `cursors_with(...)` the configuration comes from code and the variables of that component are not read either; see "Configuration from code" in that guide.

The pool size multiplies connections: instances × `DATABASE_POOL_MAX_SIZE` must not exceed PostgreSQL's `max_connections` (100 by default), leaving room for administration and deployments. In Lambda, each concurrent execution environment is an instance; with high concurrency, use RDS Proxy or a pooler.

`.env` is not loaded automatically: export the variables or use the chosen execution tool. Do not log credentials, tokens, keys or full connection URLs. Application-specific configuration belongs to its bootstrap, not to the library.

## Observability, limits and health

`run` installs a global `tracing` subscriber before reading the rest of the configuration and writes to stdout. With `otel` and `OTEL_TRACES_EXPORTER=otlp`, spans are also exported as OpenTelemetry traces; see [`guides::traces`](crate::guides::traces). Additional application layers (for example, errors to an external service) are declared with `Components::tracing_layer` and are added to the core logs; see [`guides::components`](crate::guides::components). If the application installed its own subscriber before calling `run`, it is respected and the core does not add its own. In JSON, each line is an event with the fields of the request span; use `text` only for local development.

All routes registered by the application, and `/openapi.json`, go through these layers, from outside in:

| Layer | Behaviour |
|---|---|
| CORS | Only with `CORS_ALLOWED_ORIGINS`. Answers preflight requests without reaching the application and adds the headers to every response, errors included |
| Cache | Adds `Cache-Control: no-store` to every response that does not set its own, errors included, so a CDN or proxy does not keep user data; a route that may be cached sets its own (decision `docs/decisions/0017-responses-are-not-stored-by-default.md`) |
| Request ID | Reuses `x-request-id` if it has 1–128 `[A-Za-z0-9._:-]` characters; otherwise it generates a UUID. Returns it in the response and stores it in `observability::RequestId` |
| Metrics | Duration and in-flight requests with bounded attributes; see [`guides::metrics`](crate::guides::metrics) |
| Trace | An `http_request` span with `method`, `route` (template), `path`, `request_id`, `user_id` (local UUID, only if an extractor hydrated the user) and, with OpenTelemetry traces, `trace_id`. An `INFO` event with status and latency; `5xx` responses are logged as `ERROR` |
| Panic catching | Responds with a generic `500 internal_error`; the panic hook logs the message and location |
| Timeout | After `REQUEST_TIMEOUT_SECONDS`, cancels the handler and responds `503` with `code: "request_timeout"` |

Traces **never** log headers, query strings or bodies: they can contain credentials, cursors, filters with personal data or PII. Do not add them in custom layers. `x-request-id` can be sent by the client: it is for correlation, it does not prove origin or identity. The timeout covers until the handler returns the response, not the sending of streaming bodies.

Internal errors (`ApiError::Internal`) are logged as `ERROR` with their cause chain, without PostgreSQL `DETAIL` or `HINT` (they contain row values), inside the request span, and with a backtrace if started with `RUST_LIB_BACKTRACE=1`. The client only receives the generic message. If the cause is that PostgreSQL is unavailable, it is logged as `WARN` and the response is `503 service_unavailable`. See "Technical errors" in [`guides::errors`](crate::guides::errors).

The core reserves these public routes; the application must not register them:

| Route | Use |
|---|---|
| `GET /health` | Liveness: responds `200 {"status":"ok"}` without checking dependencies, so that a PostgreSQL outage does not cause cascading restarts |
| `GET /health/ready` | Readiness: `SELECT 1` with a 2 s limit; `503 {"status":"unavailable"}` if it fails. Only `run` adds it, because it needs the pool |
| `GET /openapi.json` | Composed OpenAPI document |

Health probes are excluded from OpenAPI, from per-request traces and from the general timeout. Exposing them on a public gateway is a deployment decision.

### CORS

Disabled by default: without `CORS_ALLOWED_ORIGINS`, the API adds no headers and browsers block requests from other origins. Clients that are not browsers are not affected: CORS is not an access control.

`CORS_ALLOWED_ORIGINS=https://app.example.com,http://localhost:5173` lists exact origins in canonical form: `http` or `https` scheme, lowercase host, port only if it is not the default, no path or trailing slash. A non-canonical value, an empty entry between commas or `*` prevents startup, because it would never match the `Origin` the browser sends or it would open the API to any website.

| Header | Value |
|---|---|
| `Access-Control-Allow-Origin` | The received origin, if it is in the list; `Vary: origin` |
| `Access-Control-Allow-Methods` | `GET, POST, PUT, PATCH, DELETE` |
| `Access-Control-Allow-Headers` | `authorization, content-type, x-request-id, mcp-protocol-version, mcp-method, mcp-name` |
| `Access-Control-Expose-Headers` | `x-request-id, www-authenticate` (the OAuth challenge of a `401`, needed for an MCP client in the browser to start the login) |
| `Access-Control-Max-Age` | 600 s |

`Access-Control-Allow-Credentials` is not sent: authentication uses `Authorization: Bearer`, not cookies. If a gateway (for example, the CORS configuration of API Gateway HTTP API) already handles CORS, do not set the variable: configuring it in a single place avoids duplicate or contradictory headers.

### Graceful shutdown

With the HTTP runtime, SIGTERM or Ctrl+C stop accepting new connections, wait for in-flight requests up to `SHUTDOWN_TIMEOUT_SECONDS`, close the rest and then the pool. With `otel`, they also export the last metrics and traces. The process exits with code 0 in both cases and running out of time is logged as `WARN`. The orchestrator's grace period (for example `terminationGracePeriodSeconds`) must be longer than that timeout. In Lambda, the lifecycle is managed by the AWS runtime.

## JWT verifier

`jwt`, `better-auth-jwt` and `cognito` share a verifier; its security contract is in [`guides::authentication`](crate::guides::authentication). All configuration is validated at startup, before downloading the JWKS or connecting to the database. Common variables:

| Variable | Contract |
|---|---|
| `AUTH_JWKS_CACHE_SECONDS` | 300 by default, range 5–3600 |
| `AUTH_JWKS_MAX_STALE_SECONDS` | 3600 by default, range 0–86400. Time during which, once the cache has expired, the known keys are still used if the JWKS does not respond; `0` never uses them. See "Limits and cache" in [`guides::authentication`](crate::guides::authentication) |
| `AUTH_HTTP_TIMEOUT_SECONDS` | 5 by default, range 1–60 seconds |

### Better Auth

Requires `auth-better-auth-jwt` and `AUTH_PROVIDER=better-auth-jwt`. The algorithm is fixed: EdDSA with Ed25519.

| Variable | Contract |
|---|---|
| `AUTH_ISSUER` | Required; exact expected value of `iss` |
| `AUTH_AUDIENCE` | Required; audience that `aud` must contain |
| `AUTH_JWKS_URL` | Required; trusted public key endpoint |

### Amazon Cognito

Requires `auth-cognito` and `AUTH_PROVIDER=cognito`. Issuer, JWKS and algorithm (RS256) are derived from the user pool.

| Variable | Contract |
|---|---|
| `AUTH_COGNITO_USER_POOL_ID` | Required; `<region>_<id>`, e.g. `eu-west-1_AbCdEf123` |
| `AUTH_COGNITO_CLIENT_ID` | Required; app client whose tokens the API accepts |
| `AUTH_COGNITO_TOKEN_USE` | Required: `access` (checks `client_id`) or `id` (checks `aud`). No default value: it decides which profile arrives for provisioning |

### Generic

Requires `auth-jwt` and `AUTH_PROVIDER=jwt`.

| Variable | Contract |
|---|---|
| `AUTH_JWT_ALGORITHM` | Required: `EdDSA`, `RS256` or `ES256`, exact and with no default value |
| `AUTH_ISSUER` | Required; exact expected value of `iss` |
| `AUTH_AUDIENCE` | Required; audience that `aud` must contain |
| `AUTH_JWKS_URL` | Required; trusted public key endpoint |
| `AUTH_JWT_NAME_CLAIM`, `AUTH_JWT_EMAIL_CLAIM` | Claims of the optional profile; `name` and `email` by default |

To check `client_id` instead of `aud` or to require other claims, build [`JwtProvider`](crate::auth::providers::jwt::JwtProvider) in `build_app`; see [`guides::authentication`](crate::guides::authentication).

In Lambda, combine `runtime-lambda` with the provider feature (`auth-better-auth-jwt`, `auth-cognito` or `auth-jwt`): the API verifies the token there too, without a JWT authorizer in API Gateway (see "AWS HTTP API v2 and Lambda" in [`guides::authentication`](crate::guides::authentication)).

## PostgreSQL and TLS

PostgreSQL URLs are accepted, not keyword strings such as `host=... user=...`. The PostgreSQL parser interprets the connection and the pool applies this explicit policy:

| `sslmode` in the URL | Behaviour |
|---|---|
| Absent or `disable` | No TLS |
| `require` | TLS required with certificate and server name validation |

`prefer`, unknown modes and duplicate parameters are rejected. There is no fallback to plain text and no selection by hostname. For a remote database that must be encrypted, set `sslmode=require`; a host being remote does not enable TLS automatically. TLS uses rustls with the `aws-lc-rs` provider and the `webpki-roots` certificates. As a security measure, following the current recommendation to adopt post-quantum algorithms, it offers the hybrid post-quantum key exchange `X25519MLKEM768` first, which protects recorded traffic against future decryption with a quantum computer; it falls back to classical groups if the server does not offer it. The server only offers it from PostgreSQL 18 with OpenSSL 3.5 or later and `ssl_groups` listing it (for example `ssl_groups = 'X25519MLKEM768:X25519:prime256v1'`); PostgreSQL 18's default does not include it. Building needs a C compiler for `aws-lc-sys`.

Mozilla's public roots and an explicit Rustls provider are used. There is no configuration for private CAs, client certificates or an option to disable verification. An application that needs those capabilities must extend its integration, not ignore certificate errors. Special characters in URL credentials must be encoded correctly.

## Startup sequence

`run(components, build_app)` selects the [runtime](#runtime), validates the configuration of the declared components (creates the pool without connecting) and the common HTTP configuration, and installs the metrics and trace providers if `otel` was compiled. Any configuration error stops startup before any application code runs with [`Error::Configuration`](crate::Error::Configuration), which names the variable without showing its value. Other startup failures have their own variant (PostgreSQL or token issuer unavailable, `build_app` error, runtime); see "Startup errors" in [`guides::errors`](crate::guides::errors). Then it hands `Resources` to the factory, which builds repositories, calls `resources.auth_service(resolver).await?` if it declared `.auth()` and returns `Application`. The direct verifier downloads a usable JWKS when its service is built. Finally, `run` warns (`WARN`) about each declared component that the factory did not ask for, checks PostgreSQL if `.database()` was declared and composes the router with the common layers, OpenAPI and `/health`.

`Application::into_router` applies the same layers with the default values (no CORS, metrics on the global provider) and includes `/health` (`/health/ready` without a database check), to test the real behaviour without a listener.

The library does not create or modify the schema, does not generate SQL and does not check tables at startup. The connection check runs `SELECT 1`. The application is responsible for preparing its schema and providing routes consistent with its OpenAPI document.
