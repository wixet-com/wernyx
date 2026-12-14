# 0010 — Resource conventions live outside the core, in `wernyx-resource`

- **Status:** accepted; the repository layout ("in its own repository") is superseded by [0019](0019-libraries-in-one-workspace-applications-in-the-starter.md)
- **Date:** 2026-12-05
- **Affected guides:** [application structure](../application-structure.md), [MCP](../mcp.md)

## Context

Most APIs built on `wernyx` are pure CRUD over a few resources owned by the authenticated user, with a handful of custom use cases. Each resource still repeats the same pieces: the pagination specification (`Sort`, `Position`, `PaginationSpec`), use cases that only forward to the repository, handler bodies, router state with its `FromRef` implementations, and, when an agent must reach the same data, an MCP tool that redeclares the input, the output and the description of the REST operation. Agents are expected to get a complete experience through MCP, so nearly every REST operation will have its tool.

Removing that repetition needs conventions: a resource has an owner bound into its cursors, one operation lives in one file, a REST operation and an MCP tool are the same function, a repository is split per operation. Those conventions are one way to build an API, not the only one. `wernyx` exists to share mechanisms that any API needs (configuration, authentication, MCP authorization, errors, pagination, observability) and promises that it does not impose entities or a universal CRUD; every convention added to it would bind every application and every future breaking change of the conventions would be a breaking change of the core.

## Decision

1. **A separate crate, `wernyx-resource`**, in its own repository next to the core and the reference application, holds the resource conventions: a `#[wernyx_resource::operation]` attribute that defines an operation once and expands it into a `#[wernyx::endpoint]` handler and an MCP tool; generic CRUD use cases over per-operation repository traits that the application implements with its own SQL; the owner scope; the derive of the pagination specification; the router state; a contract test kit.
2. **`wernyx-resource` uses only the public API of `wernyx`.** It has no privileged access: anything it needs from the core is a generic mechanism that another application could use without `wernyx-resource`, and it goes into `wernyx` with its own record. Examples: `JsonSchema` on the pagination types and `ListQuery` deserializable from JSON (any list tool needs them), and MCP write tools (any agent that changes data needs them).
3. **The test for what goes where:** if a feature only makes sense with the conventions above (owner scopes, one file per operation, CRUD by trait), it belongs in `wernyx-resource`; if an application that writes every handler by hand would also want it, it belongs in `wernyx`.
4. **Using `wernyx-resource` is optional.** Hand-written handlers, use cases and tools keep working, also next to generated ones in the same module, for the operations that do not fit.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| CRUD and REST/MCP operations inside `wernyx` (a module or a feature) | Turns the core into a framework of one author's conventions; their changes would be breaking changes of the core, and applications that do not want them would still carry their concepts and documentation |
| A crate inside the `wernyx` workspace | Ties its versions and releases to the core's (`[workspace.package]`), and invites using internal APIs instead of growing the public one |
| Keep writing each resource by hand | About 400 of the 580 lines of a resource module are mechanical; each repetition is a place to drift (page rules, tool descriptions, input types) |
| A generic SQL builder or ORM to remove the repository too | Loses the schema checking of Cornucopia at generation time and the reviewed query plans; repositories stay hand-written, one per entity |

## Consequences

- Two libraries to version. `wernyx-resource` follows the breaking changes of `wernyx`'s public API, like any application.
- `wernyx` keeps its scope: the guides do not describe CRUD conventions, and the boundary rule above decides each new request.
- Applications that adopt `wernyx-resource` record it as their own decision (the reference application's rule "no universal CRUD without an agreed requirements change" is updated when it adopts it).
