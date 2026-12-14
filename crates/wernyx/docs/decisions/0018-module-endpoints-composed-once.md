# 0018 — A module's routes and tools are composed once

- **Status:** accepted
- **Date:** 2026-12-09
- **Affected guides:** [application structure](../application-structure.md) (`router.rs`), [MCP](../mcp.md) («Composition»)

## Context

A module with MCP tools composed them in `mcp.rs` and its routes in `router.rs`. Each file built the module's state from the same repository, signer and authentication, and bootstrap called both with the same arguments, cloned once for each. The two states were equal by convention only: a use case configured in one (a metric, another repository) could be missing from the other, and REST and MCP would then apply different rules to the same operation. Bootstrap also listed every module twice, once for the router and once for the tools, and a module added to one list could be forgotten in the other.

## Decision

1. **`mcp::Endpoints<U>`** (`mcp` feature) holds a module's `OpenApiRouter` and its `Tools<U>`. `Endpoints::new(router, tools)` and `Endpoints::from_router(router)` (no tools) build it; `merge` joins two; `into_parts`, `into_router` and `into_tools` take it apart for `Application::from_router`, `Resources::mcp` and tests.
2. **`router.rs` returns the module's `Endpoints`**, built from one state: the handlers' routes and the tools of `features/` take their use cases from the same value. `mcp.rs` is gone from the module structure.
3. **Bootstrap merges endpoints**: one call per module, and one `into_parts` for the application.
4. It lives in the core because a module written by hand (handlers and `Tool::read_only`) has the same two lists as one declared with `wernyx-resource`; `wernyx-resource`'s `resource!` generates `Name::endpoints(state)` on top of it.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| A tuple `(OpenApiRouter, Tools<U>)` per module | Bootstrap would merge each half by hand: the two lists come back |
| Keep `mcp.rs` and share a `state(...)` function with `router.rs` | Builds the state once per call site anyway, and bootstrap still lists each module twice |
| Rename `router.rs` to `endpoints.rs` | A more exact name, at the cost of renaming the file the structure guide, the reference application and its architecture tests require; `router.rs` already means "what the module serves" |
| `Application::from_endpoints` | `Resources::mcp` needs the tools together with the resolver before the application exists; `into_parts` keeps both entry points as they are |

## Consequences

- A module's REST operations and tools cannot be built from different states.
- Applications without MCP do not see the type: it is behind the `mcp` feature, and their `router.rs` keeps returning an `OpenApiRouter`.
- A module with tools no longer has a function that returns only its router; tests take it with `into_router()`.
