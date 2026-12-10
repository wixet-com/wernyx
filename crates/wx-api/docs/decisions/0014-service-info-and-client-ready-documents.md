# 0014 — The service's info is required, and the served document is ready for client generators

- **Status:** accepted
- **Date:** 2026-12-06
- **Affected guides:** [components](../components.md), [mcp](../mcp.md), [pagination](../pagination.md)

## Context

Frontends generate their client from `/openapi.json` (orval with Angular Query and zod, for example). The document of the reference application had two defects for them:

- Its `info` was the one `utoipa-axum` builds for any router: title `utoipa-axum`, its version and the name and email of its author. Nothing asked the application for its own, and the MCP server had a separate, optional `McpServer::named` whose default was `wx-api`'s name. The same service could announce three different identities.
- The `sort` and `direction` page parameters were `allOf: [{"type": "string", "enum": […]}, {"type": "object", "default": "id"}]`, which no value satisfies. `utoipa-gen` composes every field that has a default (or a title, description, `readOnly`, `writeOnly`) and whose type is another schema that way, and its annotation item gets `"type": "object"`. Generators reject the parameter or type it as `never`.

## Decision

1. **`Application::from_router` and `Application::new` take a `ServiceInfo`** (name, version, optional description), and it replaces the document's whole `info`: nothing of `utoipa-axum`'s stays. `wx_api::service_info!()` reads the calling crate's `Cargo.toml`, so the identity is declared once, where the version is bumped. Forgetting it is a compile error.
2. **The MCP `serverInfo` is the same `ServiceInfo`**: `Application::with_mcp` sets it, and `McpServer::named` is removed.
3. **The served document merges `utoipa`'s annotation items.** `allOf: [<inline schema>, {"type": "object", <annotations>}]` becomes the inline schema with the annotations it does not already have; after a `$ref`, the `allOf` stays and its annotation item loses `"type": "object"`. Only items with nothing but `type: object` and annotations are touched, so a real composition (an object that extends another) is unchanged. It runs once, when the application is built, over the whole document.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| An optional `Application::info(...)` | The default would still be `utoipa-axum`'s identity, and nothing reminds the application to set it |
| `info` from environment variables at startup | The version belongs to the build, not to the deployment; two sources for one value |
| Writing `PageRequest`'s parameters by hand to avoid the composition | Duplicates the field docs and rules that decision 0009 declares once, and fixes only the page parameters, not an application's own enum filters with a default |
| Dropping `#[serde(default)]` from the schema of `sort` and `direction` | Clients would lose the defaults, which are part of the contract |
| Waiting for `utoipa` to fix it | The document is served now; the merge is idempotent and becomes a no-op once `utoipa` emits the plain schema |

## Consequences

- Every application passes `wx_api::service_info!()` once, in `build_app`; a custom title is `ServiceInfo::new(...)`.
- The served document can differ from `split_for_parts()`'s in these two points; contract tests read `/openapi.json` from the built application, which is what clients see.
