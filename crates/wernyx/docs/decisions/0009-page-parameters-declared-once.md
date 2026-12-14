# 0009 — Page parameters declared once, in the core

- **Status:** accepted
- **Date:** 2026-12-04
- **Affected guides:** [pagination](../pagination.md)

## Context

Every listing DTO redeclared `limit`, `after`, `sort` and `direction` with the same attributes (`default_page_limit`, `range(min = 1, max = 100)`, `length(min = 1, max = 4096)`, `#[param(inline)]`), and copied them into an application input struct that the use case unpacked again for `PageQuery::new(limit, sort, direction, filters, after, signer)`. The core checked `1..=100` once more with its own literal, and each `PaginationSpec::position_matches` checked the length of the cursor's sort value with yet another copy of the column's limits (`1..=100` for first names, `<= 100` for last names, which may be empty), so a schema change also had to reach the cursor code. Changing the maximum page size meant editing every DTO and the core, and nothing failed if one was missed.

## Decision

1. **`PageRequest<Sort>`** in the core holds the four parameters with `#[wernyx::dto]`, so their defaults and limits are written once and documented from there. `PageQuery::new(page, filters, signer)` receives it and runs the same `Validate`, so callers outside HTTP (MCP tools, jobs) get the HTTP rules; they start from `PageRequest::first()`.
2. **`ListQuery<Sort, Filters>`** is the input type of a listing: it deserializes and validates the page part and the resource's filters, and documents both in OpenAPI in that order. Applications declare only a filters struct and an alias. Its `Deserialize` reads the map in one pass instead of using `#[serde(flatten)]`, which does not support numbers in query strings nor `deny_unknown_fields`: each page parameter is decoded into its field with the format's own rules, and the filters read the remaining keys through a view of the same map. So the same type reads a query string and a JSON object, and an MCP listing tool takes the REST input as is (with the `mcp` feature the pagination types implement `JsonSchema`).
3. **`position_matches` checks only the variant.** The cursor is HMAC-signed, so its position came from `PaginationSpec::position` on a row this server returned; its values only feed bound SQL parameters.
4. `PaginationSpec::Sort` requires `Default` (the default order, documented as the parameter's default) and `ToSchema`.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| `#[serde(flatten)] page: PageRequest<S>` inside each DTO | serde's `flatten` buffers values as strings, so `limit=20` fails to parse as a number, and it is incompatible with `deny_unknown_fields`; utoipa's `IntoParams` does not flatten either |
| A `#[wernyx::list_query]` macro that injects the four fields into the DTO | Hides fields from the reader and from the compiler's error messages; a plain generic type gives the same result |
| Keep the application input structs between handler and use case | They only copied the four fields; `PageRequest` is transport-independent already and is what the use case passes on |

## Consequences

- **Breaking:** `PageQuery::new` changes its signature and `PaginationSpec::Sort` gains bounds (see the CHANGELOG).
- Every listing shares the same descriptions for the four parameters; a resource that needs a different maximum page size cannot express it (none does today).
- `PageRequest` is `#[non_exhaustive]`: outside the crate it is built with `first()` and mutated, not with a literal.
