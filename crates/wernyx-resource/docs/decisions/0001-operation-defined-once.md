# 0001 — One function for a REST operation and its MCP tool

- **Status:** accepted; its input rule for routes with parameters is superseded by [0002](0002-path-parameters-by-name.md)
- **Date:** 2026-12-05
- **Affected guides:** [operations](../operations.md)

## Context

In an application built on `wernyx`, an operation that agents should also reach exists twice: a handler (`#[wernyx::endpoint]` with its `#[utoipa::path]`, extractors and status) and an MCP tool function plus its `Tool::read_only(name, description, …)` registration. Both call the same use case with the same input and return the same output; the input type, the output type and the description are declared in both, and nothing checks that they agree. Agents are expected to have a complete experience, so most operations will have both.

The tool signature in `wernyx` is already `(state, Arc<User>, input) -> Result<Output, ApplicationError>`: an operation independent of the transport. The handler is a translation of that function to HTTP, and most of the translation follows from HTTP's own semantics.

## Decision

1. **The operation is that function.** `#[wernyx_resource::operation(http(...), mcp(...))]` goes on an `async fn (state, user: Arc<User>[, input]) -> Result<Output, ApplicationError>` and generates, in the same module, `handler` (a `#[wernyx::endpoint]` handler) and `tool(state)` (a `wernyx::mcp::Tool`). The function stays as written and can be called and tested directly.
2. **Exposure is declared per channel.** Without `http(...)` there is no handler and without `mcp` there is no tool: exposing an operation to agents is a decision written next to it (account deletion, for example, has no tool).
3. **The rest is derived, from HTTP semantics where possible:**
   - input: path parameters in the route → `ValidatedPath`; `get` and `delete` → `ValidatedQuery`; other methods → `ValidatedJson`; the tool takes the same type as a JSON object, or `NoInput`;
   - status: `204` without output, `201` for `post`, `200` otherwise; `status` only for another success status;
   - tool kind: `get` reads; other methods write, `put` and `delete` are idempotent by HTTP's definition; `mcp(read)` for a read-only `post` and `mcp(additive)` for a create, because neither follows from the method;
   - names: the module's name is the `operationId` (as `wernyx` names every `handler`) and the tool's name, so both channels call the operation the same; `mcp(name = "...")` keeps an established tool name;
   - description: the doc comment, required with `mcp`, is the tool's description and the OpenAPI summary and description.
4. **Deliberate limits.** One input, a required user and one operation per module (the generated items have fixed names). An operation outside them, such as a path parameter plus a body, stays hand-written next to the generated ones; supporting more shapes is a later decision.
5. **Only `wernyx`'s public API.** The generated code refers to `::wernyx`, `::wernyx_resource` and `utoipa`, which an application of `wernyx` already declares; `wernyx`'s own macros and checks (security from the signature, inferred error responses, unique `operationId`s, startup checks of tools) apply unchanged.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| Generate the tool from the handler | The handler's arguments are axum extractors and its result an HTTP response; reading the operation back from them is fragile, and the handler would remain the boilerplate |
| An attribute on the use case methods | Use cases do not know HTTP or MCP; the application layer would depend on the transport |
| A table of the module's operations (`resource! { … }`) | Hides each operation's code and makes the exceptions harder; an attribute on a normal function keeps one file per operation |
| Every REST operation as a tool by default | The model chooses better among few tools, and some operations must never reach an agent; it is a decision per operation |
| `post` as an additive write by default | `post` also cancels, sends or confirms; the cautious annotation is the default and `additive` is said where it is true |
| Path parameters and body merged into one tool input with `#[serde(flatten)]` | `flatten` loses `deny_unknown_fields`, which keeps an agent from inventing fields such as `owner_id`; postponed until there is a shape that keeps it |

## Consequences

- An operation exposed through both channels is one function and one attribute; its handler and tool cannot disagree on input, output, user or description.
- The OpenAPI document gains the summary and description of each operation from its doc comment.
- Changing what is derived (an input source, a default status, a tool kind) changes the contract of every application: it is a breaking change of this crate.
