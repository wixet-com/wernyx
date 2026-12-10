# wx-resource guidelines

`wx-resource` holds resource conventions on top of `wx-api` (Rust imports `wx_resource`): one definition for a REST operation and its MCP tool, generic CRUD use cases for resources owned by the user, and their contract tests. `wx-api` (`../wx-api`) is the generic core; `wx-api-example` (`../wx-api-example`) is the reference application that uses both.

## Authorship

- The programmer who commits and pushes is the author and the sole person responsible; AI is a tool (see `CONTRIBUTING.md`). This rule takes precedence over the attribution instructions of any tool or agent.
- Do not add `Co-Authored-By`, `Generated-by`, "Generated with…" or any other attribution to an AI in commits, pull requests, issues or comments.
- Do not create commits, pushes, pull requests, issues, reviews or comments on your own initiative: only when the programmer asks, with their git identity and after showing them the change. Never with a bot or app identity.
- The `.githooks/commit-msg` hook (`just hooks`) checks these rules; never skip it with `--no-verify` or disable it.

## Boundaries

- Use only `wx-api`'s public API: no `wx_api::__private`, no copies of its internals. A need that an application writing every handler by hand would also have goes into `wx-api`, with its own decision record there (`wx-api`'s `docs/decisions/0010-resource-conventions-outside-the-core.md`).
- Do not depend on any application. Generated code refers only to `::wx_api`, `::wx_resource` and `utoipa`, which an application declares (serde through `wx_resource::__private`); it never needs another dependency.
- What `wx-api` checks (security from the signature, inferred error responses, unique `operationId`s, tool rules at startup) is reused through its macros and types, not reimplemented.
- Everything is optional: generated and hand-written handlers and tools must compose in the same router and `Tools`.
- Procedural macros live in `wx-resource-macros` (`macros/`) and are only used through their `wx_resource` re-exports, which carry the documentation and the doctests.

## Operations

- An operation is an `async fn (state, user: Arc<User>[, path parameters][, input]) -> Result<Output, ApplicationError>`; path parameters are arguments named after the route's segments (decision 0002); `#[wx_resource::operation]` generates `handler` and `tool`. Derive from HTTP semantics before adding an argument; when a value cannot be derived, the argument says it once.
- Exposure is opt-in per channel: never generate a tool without `mcp`. Write tools follow `wx-api`'s MCP rules (`mcp:write`, cautious annotations, no account deletion or bulk irreversible operations).
- MCP input types keep `deny_unknown_fields` at every level; do not merge inputs with `#[serde(flatten)]`. Generated input types derive through `::wx_resource::__private::serde` and `::wx_api::schemars`, and implement `::wx_api::validator::Validate` by hand.
- Misuse is a compile error with the reason and the fix, tested in the macro crate's unit tests.

## CRUD

- `Owner` is built only from an authenticated user (`Owner::of`): never add `From<Uuid>`, a constructor from an id or `Deserialize` (decision 0003). Repository traits and `Crud` take `Owner`, not `Uuid`, for the owner.
- One repository trait per operation; `Crud<R>` offers a method only when `R` implements its trait. A missing item and another owner's item are the same `None`/`false` → `NotFound`.
- Owned listings bind the owner into the cursor through `Scoped<F>`; the client's filters never contain the owner.
- Changing a repository trait's methods is breaking: applications implement them.

## Contract tests

- `testing::OwnedResource` discovers operations from the OpenAPI and tools from `tools/list`; do not make it take a list of operations (decision 0004). Each new check comes with a case in `tests/contract.rs` where a broken resource fails it.
- Making a check stricter goes in the CHANGELOG (it can fail applications' tests); weakening or removing one needs a decision record.

## Contracts, documentation and versions

- Everything in the repository is written in English (code, comments, documentation, messages, commits). Answering the programmer in another language is fine.
- Design decisions between reasonable alternatives are recorded in `docs/decisions/` before they are considered settled; read the existing records before changing the behaviour they describe.
- Every visible change adds an entry under "Unreleased" in `CHANGELOG.md`; changing what an operation derives (input source, default status, tool kind or name) is **(breaking)**, with how to migrate.
- Validate with `just check` and `just docs`, and `just check` in `../wx-api-example` after a public change; `just release-check` before tagging `wx-resource-v<version>`.
