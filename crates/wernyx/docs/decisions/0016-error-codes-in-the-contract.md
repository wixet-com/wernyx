# 0016 — Each error response lists its codes, and a `409` is declared once

- **Status:** accepted
- **Date:** 2026-12-07
- **Affected guides:** [errors](../errors.md), [components](../components.md) («Error responses added by the core»), [authentication](../authentication.md)

## Context

A frontend generated from `/openapi.json` (orval, without zod) audited the contract. Every error response pointed to the same `ApiErrorResponse` with `code: string`, so the codes a client can act on were only in descriptions: `user_in_use` was written by hand in the `409` of a handler, apart from the `Conflict { code: "user_in_use", … }` its use case returned, with nothing relating the two. Three more findings made errors harder to handle than needed:

- A `422` had two shapes. A broken `validator` rule gave `validation_error` with `errors` keyed by field, while a value of the wrong type (`{"name": 42}`) or a missing field gave `invalid_request` with no field, so a form could only show it above itself.
- A valid identity without a local user got the same `403 forbidden` as a use case that forbids an operation, so the client could not offer to complete the sign-up.
- `ApiErrorResponse.errors` was documented as nullable and optional, two ways to be empty.

## Decision

1. **Each error response lists its codes** as an enum: a schema `ApiErrorResponse_<codes joined by _or_>` that extends `ApiErrorResponse` (`allOf`) with `code` restricted to them, shared by the operations with the same set. `routes!` computes the set: the core's own codes from what the operation declares, the code of the `ApplicationError` behind a status the handler declares (`404 not_found`, `403 forbidden`), and the `409` codes from `Conflicts<...>`.
2. **A `409` is declared once**, as a unit type implementing `application::ConflictCode` (`CODE`, `MESSAGE`). The use case returns it with `.into()`; the handler lists `http::Conflicts<T>` (or a tuple) in `responses(...)`, which writes the enum and the description. A `409` without its codes panics in `routes!`, since they cannot be inferred.
3. **Every `422` is `validation_error`**, with `errors` keyed by path in the `validator` syntax (`items[0].name`, `__all__` for the whole request). A value that does not deserialize is reported at its path, from `serde_path_to_error`, which axum already uses, with `required`, `invalid_type`, `unknown_field` or `invalid_value`. Its message never repeats the received value. `invalid_request` disappears.
4. **`403 account_not_linked`** for a valid identity without a local user, in REST and MCP; `forbidden` stays for use cases.
5. **`errors` is optional, not nullable**, as it is serialized.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| An `x-wernyx-error-codes` extension on each response | Generators ignore it: each frontend needs its own tool to read it, and oasdiff does not compare it |
| One global `ErrorCode` enum for `ApiErrorResponse.code` | It hides which operation returns which code; every new code would change every response |
| An inline `allOf` per response | The same sets repeated in every operation, and one generated type per operation and status |
| Parsing the code from the `409` description | A convention over prose, still written twice |
| A derive or a macro for `ConflictCode` | Three lines of an impl do not need one, and a plain trait reads the same in every editor |
| Keeping `invalid_request` for type errors | Two shapes of `422` for one fact, "this field is wrong"; the path is available at no cost |

## Consequences

- Client generators produce a type per set of codes (`ApiErrorResponseUserInUse`), and `contract-compat` (oasdiff, with `--flatten-allof`) sees codes added to or removed from a response.
- Adding a code to an operation's response is reported as breaking by oasdiff (a client may switch over the codes), so it needs a version bump like any other breaking change.
- **(breaking)** for clients that compared `invalid_request` or the `forbidden` of an unlinked identity.
- The `invalid_cursor` code is inferred from a query parameter named `after`, the one of `PageRequest`.
- Telling the error kinds apart relies on serde's message prefixes (`missing field`, `invalid type`…), stable for years; an unknown one is still reported at its path as `invalid_value`.
