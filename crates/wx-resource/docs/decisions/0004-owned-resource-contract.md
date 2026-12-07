# 0004 — One contract test per owned resource, discovered from its router and tools

- **Status:** accepted
- **Date:** 2026-12-06
- **Affected guides:** [testing](../testing.md)

## Context

An owned resource's security does not depend on the resource: every operation needs a linked user, the other user gets `404` and does not see the item, the input never names an owner or an id, a listing's cursor only works for its owner, and write tools need `mcp:write`. Each module tested these properties by hand, operation by operation, over REST and again over MCP: in the products module they were most of its tests, and a new operation was only covered if its author copied them. `Crud` and `#[operation]` make most of them hold by construction, but a repository with SQL that forgets `user_id` breaks isolation without breaking anything else, so they still have to be tested against the module.

## Decision

1. **`testing::OwnedResource`** runs the whole contract against the module's real router and tools, built by closures that share one fake repository, with two users. The module writes one test with a valid create body and, if it has updates, a valid update body.
2. **Operations are discovered, not listed.** The routes come from the router's OpenAPI (the collection and the item path below it, by method); the tools from `tools/list`, by the operation's id; the update tool's input field from its schema. Adding an operation adds its checks.
3. **`check` returns what it checked**, so the module's test asserts the number of operations and tools and a forgotten route does not pass silently.
4. **The authentication part is in `wx-api`** (`auth::testing::assert_user_required`): any module with protected routes needs it, not only owned resources (`wx-api`'s decision 0010).
5. **The kit fails on purpose in its own tests**: a repository that ignores the owner must make it panic, so a check that stops checking is noticed.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| Generate the tests from `#[operation]` | The macro sees one function, not the module's router, repository or the other operations; the contract is about the composition |
| A list of operations given by the module | The list drifts from the router; discovery plus the returned count fails when an operation is added without being covered |
| Test against PostgreSQL only | Slower and needs Docker for every run; the kit runs with the fake repository in `cargo test`, and the PostgreSQL tests still check the SQL's owner scope |
| One generic test per operation kind (`assert_get_is_scoped(...)`) | The same calls repeated per operation in every module, which is the copying this removes |

## Consequences

- An owned module's ownership tests are one test; its file keeps only its own rules.
- The kit's checks are part of this crate's contract: making one stricter can fail applications' tests, so it is listed in the CHANGELOG, and a weaker one is a security change that needs a decision.
- The kit assumes the conventions of this crate (collection and item paths, `id` in the response, tool names from the operations). A resource outside them uses `assert_user_required` and its own tests.
