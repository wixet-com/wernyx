# 0002 — Path parameters are arguments named after the route

- **Status:** accepted
- **Date:** 2026-12-05
- **Supersedes:** the input rule of [0001](0001-operation-defined-once.md) for routes with parameters (item 3, first bullet, and the "one input" limit of item 4)
- **Affected guides:** [operations](../operations.md)

## Context

Under 0001, a route with parameters took its whole input from the path (`IdRequest` for `{id}`), so an operation could not have path parameters and a body, or path parameters and a query string. Editing a resource (`PATCH /products/{id}`) and nested listings (`GET /users/{id}/products`) need both, and editing is what agents need next to create and delete.

The HTTP side is easy: a handler takes `ValidatedPath` and `ValidatedJson` together. The MCP side is not: a tool takes one JSON object. Merging the path struct and the body into one object with `#[serde(flatten)]` was rejected in 0001, because serde does not support `deny_unknown_fields` with `flatten`, and closed inputs are what keeps an agent from inventing fields such as `owner_id`.

## Decision

1. **A path parameter is an argument named after its segment.** `{id}` in the route is the argument `id: Uuid` of the operation, in any position after the user. Every segment needs its argument, and the macro says which one is missing. The rest of the arguments is at most one input: the query string for `get` and `delete`, the body for the other methods.
2. **The macro generates the path struct.** The handler extracts `ValidatedPath` of a hidden struct with one field per parameter (`IntoParams` in the path, `deny_unknown_fields`), so the OpenAPI parameters and the `400 invalid_path` errors are those of any `ValidatedPath`.
3. **The tool's input is one closed object with a field per argument.** Without path parameters the input type is the tool's input, as before. With them, the macro generates an object with the parameters and, if there is one, the input under the argument's name: `{"id": "…", "changes": {"name": "…"}}`. Both levels have `deny_unknown_fields`, and validation errors of the input are reported under its name (`changes.name`).
4. **One way.** A route with parameters is always written this way; taking `IdRequest` as the whole input of such a route no longer compiles, with the reason.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| Keep a path struct (`IdRequest`) and add a body argument | Two forms for the same route, and the tool would need `flatten` or a nested `path` object (`{"path": {"id": …}}`) that reads badly for an agent |
| Flatten the input into the tool's object (`{"id": …, "name": …}`) | Requires `flatten`, which loses `deny_unknown_fields`; generating a merged struct would need the input's fields, which a macro on the function cannot see |
| Infer path parameters by type (`Uuid` arguments) | Ambiguous with two parameters or a `Uuid` in the input; the name is already in the route |
| Descriptions for path parameters in the attribute | More to write for little: the operation's doc comment says what the id is; added later if a contract needs it |

## Consequences

- An operation can edit a resource, read one by id or list a nested collection, with one function for REST and MCP.
- Path parameters have no description in OpenAPI or in the tool's schema; their name, type and the operation's doc comment describe them.
- The tool of an operation with path parameters and an input has a nested input; its schema says so, and the field is named by the argument (`changes`, `query`), which is part of the contract.
