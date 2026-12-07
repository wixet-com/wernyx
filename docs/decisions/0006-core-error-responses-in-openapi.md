# 0006 — Core error responses added to OpenAPI by inference

- **Status:** accepted
- **Date:** 2026-12-04
- **Affected guides:** [components](../components.md) («Error responses added by the core»)

## Context

Each handler listed by hand the errors that the core produces, not the handler: `401`, `403` and `503` from authentication, `400`, `413`, `415` and `422` from the JSON body, `400` and `422` from the query, `500` and `503` from any operation. Those were about nine lines per handler, with descriptions that differed between modules, and with gaps: operations that use PostgreSQL did not document the `503` the core returns when it is unavailable or the request times out. A path parameter that did not parse answered with axum's plain text, outside the `ApiErrorResponse` envelope.

## Decision

1. **`routes!` completes each operation** with the core's error responses, inferred from what the `#[utoipa::path]` declares: `bearerAuth` security, request body, query and path parameters. `500` and `503` are added to every operation. All have `ApiErrorResponse` as their body.
2. **What the handler declares wins:** a status already present is not touched, so business responses and more precise descriptions stay.
3. **`http::ValidatedPath`** extracts path parameters with the common envelope (`400 invalid_path`), so the inferred `400` is true for path parameters too. The example application checks with an architecture test that handlers do not use axum's `Path`, `Query` or `Json` extractors.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| Ready-made groups (`IntoResponses` types) that each handler adds to `responses(...)` | Less repetition, but each handler still has to choose the right groups; forgetting one leaves the gap that exists today |
| Infer from the handler's extractors instead of the annotation | Not possible: the macro sees the documentation, not the function's types |
| Keep them by hand | Repetition, inconsistent descriptions and missing `503`s |

## Consequences

- Handlers document only success and business errors.
- The inference depends on the annotation matching the extractors: a request body without `request_body` in the annotation would not get its `413`/`415`. `#[wx_api::endpoint]` writes `params(...)` and `request_body` from the `Validated*` extractors (decision 0008), so they cannot disagree.
- Every operation documents `503`, also those that do not use PostgreSQL: the request timeout applies to all of them.
