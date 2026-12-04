# Decision log

Each record captures a design decision in `wx-api` that cannot be deduced from the code: the problem, what was decided, the rejected alternatives and what it costs. Behaviour and configuration are documented in the guides (`docs/`); the reasons stay here, so the same discussion is not reopened without the same data.

When to write a record: when choosing between reasonable alternatives with security, compatibility or operational consequences, or when changing an earlier decision. A change that only follows an already written rule does not need one.

Format: `NNNN-title.md`, numbered in order and in English. A record is not rewritten when the decision changes: it is marked as "Superseded by NNNN" and a new one is created.

| Record | Status |
|---|---|
| [0001 — Stale JWKS keys when the issuer does not respond](0001-stale-jwks-keys.md) | Accepted |
| [0002 — Optional OpenTelemetry traces from the `tracing` spans](0002-opentelemetry-traces.md) | Accepted |
| [0003 — English for code and documentation](0003-english-texts.md) | Accepted |
| [0004 — aws-lc-rs as the TLS provider for PostgreSQL](0004-aws-lc-rs-tls-provider.md) | Accepted |
