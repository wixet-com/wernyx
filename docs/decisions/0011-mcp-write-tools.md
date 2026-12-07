# 0011 — MCP write tools behind their own scope

- **Status:** accepted
- **Date:** 2026-12-05
- **Affected guides:** [MCP](../mcp.md), [metrics](../metrics.md)

## Context

The MCP server only had read tools (`Tool::read_only`), on purpose: a model can make mistakes or be steered by what it reads (*prompt injection*), and a read can at worst show the user their own data. Agents are expected to give a complete experience, though: editing the user's profile, creating a product, closing an order. Without write tools, the agent has to send the user to another interface for anything that changes data, and every application that wants it would build its own unsafe workaround.

What a write adds to the threat model is not access to other users' data (the tool still receives the token's user and calls the same use case as the REST operation, with the same authorization) but effects the user did not intend. The defences against that are the user's consent to let agents write, the client's confirmation before a destructive call, and keeping irreversible bulk operations out of reach.

## Decision

1. **`Tool::write`** builds a write tool next to `Tool::read_only`, with the same signature and the same checks at startup. The constructor fixes the annotations the client sees, so the kind of tool and its annotations cannot disagree:
   - `readOnlyHint: false`, `openWorldHint: false`;
   - `destructiveHint: true` and `idempotentHint: false` by default, the cautious values (the protocol's own defaults) that make clients ask the user before running it;
   - `.additive()` (only adds data, never overwrites or deletes) and `.idempotent()` (repeating it has no further effect) relax them. They only exist on the write builder (`WriteTool`), so a read-only tool cannot be annotated as anything else.
2. **A separate scope, `mcp:write`**, on top of `mcp:read`: reading stays the base of every token (a token with only `mcp:write` is refused), and a write tool runs only if the token also has `mcp:write`. The user grants it in the authorization server's consent, so they decide whether agents may write, and a client or user that only wants reads can request a token without it.
3. **The server requests the scopes its tools need**: `mcp:read`, plus `mcp:write` if any tool writes, in the `401` challenge and in `scopes_supported`. A server without write tools announces exactly what it did before.
4. **Step-up with a read-only token.** The write tools are listed for every token, so the agent knows they exist. Calling one without `mcp:write` answers the HTTP request with `403 insufficient_scope` and `WWW-Authenticate: Bearer error="insufficient_scope", scope="mcp:read mcp:write"`, as the MCP authorization specification describes, so the client can ask the user for the extra permission. The authorization layer reads the body only for those requests (a token without `mcp:write` on a server with write tools), within the same 1 MiB limit.
5. **The protection is in the dispatch.** The authorization layer's answer is a signal for the client; the check that protects the data is in the tool dispatch, which refuses a write tool without `mcp:write` whatever reached it (for example, a message the layer did not recognise as a call), with an `isError` result `insufficient_scope`. The `mcp.server.operation.duration` metric gains the `error.type` value `insufficient_scope` for it.
6. **What to expose** (guidance, not checked by the core): the operations an agent needs to complete a task for the user, through the same use cases as REST. Not account deletion, bulk deletions or other irreversible operations on many records; those stay in interfaces where the user acts directly.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| Keep MCP read-only | Agents cannot complete tasks; applications would build their own, less safe, write paths |
| Write tools under `mcp:read` | The user could not consent to reads without also allowing writes |
| A scope per tool or per resource (`products:write`) | Scopes are shown in the consent and requested by generic clients; a long, application-specific list is harder to understand and the core could not request it. Finer rules belong in the use cases' authorization |
| Hide the write tools from tokens without `mcp:write` | The agent would not know the operation exists and the client would never ask for the permission |
| Only the `403` in the authorization layer | It reads the body with its own parser; if rmcp read a message differently, a write could run without the scope. The dispatch check does not depend on parsing |
| Only the error inside the tool result | Clients cannot start the step-up from a tool result; the HTTP challenge is what the specification defines |
| A required confirmation argument (`confirm: true`) | The model fills the arguments itself; confirmation belongs to the client, guided by the annotations |
| Writable annotations on any tool (`.destructive(false)` on `Tool`) | A read-only tool could be annotated as destructive, or a write one as read-only; the type decides instead |

## Consequences

- `Tools::tool` accepts `impl Into<Tool<U>>`, so it takes both kinds.
- `mcp::testing::TOKEN` has both scopes and `READ_ONLY_TOKEN` only `mcp:read`, to test the refusal.
- The authorization server must offer `mcp:write` for the resource (for Better Auth, in `scopes`) and show it in the consent page.
- The rule in `AGENTS.md` that only allowed read tools now allows write tools under these conditions.
