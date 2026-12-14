# 0008 — OpenAPI security and input derived from the handler's signature

- **Status:** accepted
- **Date:** 2026-12-04
- **Affected guides:** [components](../components.md) («Operation derived from the signature»)

## Context

Whether an operation is protected was declared twice: the handler's signature extracts `CurrentUser` (which answers `401` without a valid credential) and `#[utoipa::path]` declares `security(("bearerAuth" = []))`. Nothing related the two. Without the attribute, the operation stayed protected but was documented as public: no lock in the UI, generated clients without the token and without the `401`/`403` responses. Without the extractor, the operation was public while the document, and whoever reviewed it, said it was protected.

## Decision

1. **`#[wernyx::endpoint]`**, placed above `#[utoipa::path]`, adds the `security` item from the handler's arguments: `CurrentUser` → `bearerAuth` required; `OptionalUser` → `security((), ("bearerAuth" = []))`, anonymous or authenticated; neither → public. `routes!` then adds the authentication responses from that security (decision 0006) and `Application` the scheme (decision 0005).
2. **Writing `security(...)` by hand under the macro is a compile error**, also when the handler does not extract the user, so a protected-looking public operation cannot be written.
3. **The input follows the same rule:** each `ValidatedPath<T>`/`ValidatedQuery<T>` adds `T` to `params(...)` in signature order, and `ValidatedJson<T>` sets `request_body = T`. Writing `params` or `request_body` by hand is a compile error when an extractor provides it, and allowed otherwise (multipart bodies, headers), since the macro has nothing to derive them from. This closes the gap decision 0006 left: the core error responses are inferred from an annotation that now cannot disagree with the extractors.
4. **Handlers are named after their module.** With one operation per file every function is called `handler`, and utoipa used that name as the `operationId` of all of them, which OpenAPI requires to be unique and client generators turn into method names. The macro sets `operationId` to the module's name for a function called `handler` (other names are kept, and a hand-written `operation_id` wins), and `Application` panics when built if two operations share one.
5. The example application checks with an architecture test that every handler with `#[utoipa::path]` carries `#[wernyx::endpoint]` right above it, and that `CurrentUser`/`OptionalUser` are not hidden behind type aliases.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| An architecture test comparing the signature with the attribute | Detects the mismatch only when the tests run; the macro makes it impossible to write |
| Derive it in `routes!` from the handler's type | `routes!` only sees the function's name; telling whether an argument is `CurrentUser` from its type needs specialization, which stable Rust lacks |
| Check it at startup | Neither axum nor the core can inspect a handler's extractors at runtime |
| Replace `#[utoipa::path]` with a wernyx attribute that forwards to it | Hides utoipa's documented syntax behind another one for a single item |

## Consequences

- One more attribute per handler, in exchange for removing `security(...)`, `params(...)` and `request_body` from each one; the input type is written once, in the signature.
- The extractor is recognised by its type name. An alias (`type Me = CurrentUser<User>`) would leave a protected operation documented as public; the example application forbids such aliases in its architecture test.
- A future extractor that authenticates differently (an API key, a role) must be added to the macro, not declared by hand.
