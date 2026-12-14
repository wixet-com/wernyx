# Decision log

Each record captures a design decision in `wernyx` that cannot be deduced from the code: the problem, what was decided, the rejected alternatives and what it costs. Behaviour and configuration are documented in the guides (`docs/`); the reasons stay here, so the same discussion is not reopened without the same data.

When to write a record: when choosing between reasonable alternatives with security, compatibility or operational consequences, or when changing an earlier decision. A change that only follows an already written rule does not need one.

Format: `NNNN-title.md`, numbered in order and in English. A record is not rewritten when the decision changes: it is marked as "Superseded by NNNN" and a new one is created.

| Record | Status |
|---|---|
| [0001 — Stale JWKS keys when the issuer does not respond](0001-stale-jwks-keys.md) | Accepted |
| [0002 — Optional OpenTelemetry traces from the `tracing` spans](0002-opentelemetry-traces.md) | Accepted |
| [0003 — English for code and documentation](0003-english-texts.md) | Accepted |
| [0004 — aws-lc-rs as the TLS provider for PostgreSQL](0004-aws-lc-rs-tls-provider.md) | Accepted |
| [0005 — Routes declared once, from `#[utoipa::path]`](0005-routes-declared-once.md) | Accepted |
| [0006 — Core error responses added to OpenAPI by inference](0006-core-error-responses-in-openapi.md) | Accepted |
| [0007 — Input rules declared once, documented by a macro](0007-input-rules-declared-once.md) | Accepted |
| [0008 — OpenAPI security and input derived from the handler's signature](0008-security-derived-from-the-signature.md) | Accepted |
| [0009 — Page parameters declared once, in the core](0009-page-parameters-declared-once.md) | Accepted |
| [0010 — Resource conventions live outside the core, in `wernyx-resource`](0010-resource-conventions-outside-the-core.md) | Accepted; its repository layout superseded by 0019 |
| [0011 — MCP write tools behind their own scope](0011-mcp-write-tools.md) | Accepted |
| [0012 — A listing's keyset specification declared once](0012-keyset-specification-declared-once.md) | Accepted |
| [0013 — Router states derive `FromRef`, also when generic](0013-router-state-derives-from-ref.md) | Accepted |
| [0014 — The service's info is required, and the served document is ready for client generators](0014-service-info-and-client-ready-documents.md) | Accepted |
| [0015 — A change's fields may be left out, never `null`](0015-changes-are-optional-not-nullable.md) | Accepted |
| [0016 — Each error response lists its codes, and a `409` is declared once](0016-error-codes-in-the-contract.md) | Accepted |
| [0017 — Responses are not stored by default](0017-responses-are-not-stored-by-default.md) | Accepted |
| [0018 — A module's routes and tools are composed once](0018-module-endpoints-composed-once.md) | Accepted |
| [0019 — The libraries share one workspace; applications live in `wernyx-starter`](0019-libraries-in-one-workspace-applications-in-the-starter.md) | Accepted |
| [0020 — The crates are named after the stack: `wernyx` and `wernyx-resource`](0020-crates-named-after-the-stack.md) | Accepted |
