# 0005 — Routes declared once, from `#[utoipa::path]`

- **Status:** accepted
- **Date:** 2026-12-04
- **Affected guides:** [components](../components.md) («Routes and OpenAPI, declared once»), [application structure](../application-structure.md) (`router.rs`)

## Context

Each route was written three times: the method and path in `#[utoipa::path]`, again in `Router::route`, and the handler in the `#[openapi(paths(...))]` list of the module. Nothing checked that the three agreed: a renamed path or a forgotten entry left `/openapi.json` describing an API different from the one served, and every new endpoint repeated the same lines.

`utoipa-axum` solves this with `OpenApiRouter` and `routes!`, which read the method and path from the attribute. But its `routes!` only accepts plain paths (`list_items`), not generic handlers (`handler::<R>`), and the modules' handlers are generic over their repository so that tests can use fakes.

## Decision

1. **`OpenApiRouter` from `utoipa-axum`** (re-exported as `wx_api::utoipa_axum`) carries the routes and their document together. Modules return it; `Application::from_router` takes the merged result.
2. **Own `wx_api::routes!` macro** with the same output as `utoipa_axum::routes!` (schemas, paths and `MethodRouter`) that accepts generic handlers: it registers `a::b::handler::<R>` and reads the documentation of `a::b::__path_handler`.
3. **One path per call:** `utoipa_axum` routes every handler of a call on every path of the call, so mixing paths would serve handlers at the wrong path. `wx_api::routes!` panics when building the router if the paths differ.
4. **`bearerAuth` added by `Application`** when an operation requires it, instead of a `modifiers(&BearerAuth)` per module.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| Keep the three declarations and add a test comparing router and document | Detects the drift but keeps the repetition in every endpoint, and the test needs to enumerate the routes, which axum does not expose |
| `utoipa_axum::routes!` with non-generic handlers (repositories as `Arc<dyn Trait>`) | The repository traits use `async fn` (not object-safe without boxing every future); it changes every module and its tests to save a macro |
| A wx-api router type instead of `OpenApiRouter` | Reimplements `merge`, `nest`, `layer` and `with_state` for no gain |

## Consequences

- A route is declared once; the router and `/openapi.json` cannot disagree on method or path.
- The macro uses `utoipa::Path` and the hidden traits `utoipa::__dev::{Tags, SchemaReferences}`, like `utoipa_axum::routes!` itself. A `utoipa` update can change them; `tests/routes.rs` covers routing, tags, schemas and the path check, and `utoipa` and `utoipa-axum` are updated together.
- `utoipa_axum` is part of the public API: bumping its minor version (0.x) is a breaking change in `wx-api`.
- New dependency `pastey` (maintained successor of `paste`, already used by `utoipa-axum`) to build the `__path_` name.
