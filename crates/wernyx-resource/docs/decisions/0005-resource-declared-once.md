# 0005 — A resource is declared once and its CRUD operations are generated

- **Status:** accepted
- **Date:** 2026-12-08
- **Affected guides:** [Resources](../resources.md), [Operations](../operations.md)

## Context

With `#[wernyx_resource::operation]` (0001) and `Crud` (0003), each CRUD operation of an owned resource was a function of a few lines whose body was one call to `Crud`. A module still wrote five of them, the same in every resource but for the nouns and the DTOs, and listed them twice more: in `router.rs` and in `mcp.rs`. A pure CRUD resource of two fields was about 280 lines of operations and composition that said nothing about the resource. Most resources of the APIs built on `wernyx` are pure CRUD, sometimes partial (read-only, or without create and delete), and usually with one or two operations of their own (share an item, duplicate it).

## Decision

1. **`resource!` declares the resource**: its plural name and item (`Products<R: ProductRepository>: Product`), the collection's path, the user, the state, the generated operations and the custom ones. The names of the operations, their paths, MCP kinds and default texts are derived from it.
2. **Only the listed operations are generated** (`list`, `get`, `create`, `update`, `delete`), each with the bounds of its own repository trait, so a partial CRUD needs only those traits. The inputs are the module's DTOs, converted to the repository's types with `From`; the listing names its keyset (`pagination = ProductPagination`) because its sort is part of the REST contract and its types must be concrete.
3. **Each generated operation is a `#[wernyx_resource::operation]`** in a module named after it next to the declaration, so it is exactly what a hand-written one would be: same handler, tool, OpenAPI and contract test.
4. **Custom operations are listed in the same declaration.** `#[wernyx_resource::operation]` now also generates `__routes` and `__tools`, with one signature whether the operation is exposed through REST, MCP or both; `resource!` composes generated and custom operations through them into `Name::router(state)` and `Name::tools(&state)`. A generated operation that needs other rules is removed from `operations` and written as a custom one with the same name.
5. **One state for REST and MCP**, generic over the repository: the custom operations take what they need from it through `FromRef`. Without a declared state, `ResourceState` (`Crud` and the `AuthService`).

## Rejected alternatives

| Alternative | Why not |
|---|---|
| A `Crud` that implements the HTTP handlers itself (generic handlers, no generated code) | utoipa's path documentation is generated per function and needs concrete types; the operations, their names and descriptions would not be in the OpenAPI document or `tools/list` per resource |
| A derive on the model (`#[derive(Resource)]`) | The model is a domain type; the declaration needs the DTOs, the user and the state, which belong to the HTTP boundary |
| Generating the SQL and a generic PostgreSQL repository | Gives up Cornucopia's schema-checked SQL (0003); the repetition left in repositories is the row mapping, which Cornucopia's shared row types remove |
| Custom operations composed by hand next to `Name::router` | The list of operations would be written in two places again, and a custom operation could reach REST but be forgotten in MCP |
| An override syntax for generated operations (`create = custom_create`) | Listing the custom operation in `custom` does the same with one rule less |
| A sort type instead of the keyset in `list` | With only the sort, the keyset's position types are generic and the generated futures cannot be proven `Send` |

## Consequences

- A pure CRUD module declares the resource and writes its DTOs, repository and SQL; the operations, the router and the tools are generated.
- The default texts are generic ("Lists the authenticated user's products"); an operation whose rules or filters matter to the caller gets a doc comment, which replaces them.
- Changing what `resource!` derives (names, paths, default texts, kinds) changes the contract of every application that uses it and is breaking.
- Singular resources (a profile, keyed by the owner) are covered by 0006. Nested ones (`/shops/{shop_id}/products`) are not covered yet.
