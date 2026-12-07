# Changelog

Changes in `wx-resource` by version, in the [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) format. The crate follows [semantic versioning](https://semver.org/) with Cargo's rule for `0.x`: a breaking change bumps the minor version (0.1 → 0.2) and a compatible one, the patch version. A change in what an operation derives (input source, default status, tool kind or name) changes the contract of every application and is breaking.

Each breaking entry is marked **(breaking)** and says how to migrate.

## [Unreleased]

Will be released as 0.1.0.

### Added

- `#[wx_resource::operation(http(...), mcp(...))]`: an async function `(state, user: Arc<User>[, path parameters][, input]) -> Result<Output, ApplicationError>` exposed as a REST handler (`handler`, through `#[wx_api::endpoint]`) and as an MCP tool (`tool(state)`), with the input source, status, tool kind and scope, names and descriptions derived from the function, the HTTP method and the doc comment. `Done`, the `{}` output of the tool of an operation that returns nothing. Requires `wx-api` with the `mcp` feature. Path parameters are arguments named after the route's segments (`{id}` → `id: Uuid`), next to one query or body input; with them, the tool's input is a closed object with a field per argument (`{"id": …, "changes": {…}}`). See `guides::operations` and `docs/decisions/0001-operation-defined-once.md` and `0002-path-parameters-by-name.md`.
- `Owner`, the authenticated user as the owner of a resource, built only with `Owner::of(&user)` (no conversion from a `Uuid`, no `Deserialize`), and `Scoped<F>`, a listing's filters bound to their owner. `crud`: the use cases of a resource owned by the user (`Crud<R>`: `create`, `get`, `update`, `delete`, `list`, with `NotFound` for what is missing or another owner's, and cursors bound to the owner) over one repository trait per operation (`Resource`, `Create`, `Get`, `Update`, `Delete`, `List`). See `guides::crud` and `docs/decisions/0003-owned-crud-over-operation-traits.md`.
- `testing::OwnedResource` (feature `test-util`): the contract of a resource owned by the user, checked over all its REST operations and MCP tools, found in the router's OpenAPI and `tools/list`: a linked user is required, the other user gets `404` and does not see the item, `id`/`user_id`/`owner_id`/`owner` are rejected in the input, the listing's cursor is bound to its owner, and write tools need `mcp:write`. See `guides::testing` and `docs/decisions/0004-owned-resource-contract.md`.
