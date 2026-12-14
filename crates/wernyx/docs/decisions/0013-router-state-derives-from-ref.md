# 0013 — Router states derive `FromRef`, also when generic

- **Status:** accepted
- **Date:** 2026-12-06
- **Affected guides:** [components](../components.md)

## Context

`CurrentUser` takes the `AuthService` from the router state (`AuthService<U>: FromRef<S>`), so every module with protected routes has a state struct with its use cases and the service, and one `impl FromRef<State> for Field` per field. The impls are identical (`state.field.clone()`), five lines each, and they repeat the state's generics and bounds. Axum's `#[derive(FromRef)]` would write them, but it rejects generic structs, and every module of the reference application is generic over its repository (`ProductsState<R>`) so that tests use fakes. The impls cannot be replaced by a generic state type in the core: `impl FromRef<wernyx::State<UseCases<R>>> for UseCases<R>` in the application breaks the orphan rule, so the state must be the application's own type.

The derive was planned for `wernyx-resource` (`module_state!`), but every module needs it, including those with hand-written use cases; by decision 0010 it belongs in the core.

## Decision

1. **`#[derive(wernyx::FromRef)]`** on a struct with named fields writes `impl FromRef<State<…>> for FieldType` for each field, with the state's generics and a `FieldType: Clone` bound (not `R: Clone`).
2. **One field per type.** Two fields of the same type are a compile error that says why (a handler extracts by type); `#[from_ref(skip)]` leaves a field out.
3. **`Clone` stays a separate derive**, as with Axum's: `Router::with_state` needs it, and the reader sees it.
4. A value derived from another field (the `Crud` inside the use cases) is a field of its own, built once in `router` and cloned; the clones share the same pool and signer.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| Axum's `#[derive(FromRef)]` (its `macros` feature) | Does not support generics |
| A generic state type in the core (`wernyx::ModuleState<S, U>`) | The application cannot implement `FromRef` from a foreign type to its own use cases' type parameters (orphan rule), and handlers would extract the whole state |
| A `module_state!` macro that also writes the `router` function | Hides the routes; `wernyx::routes!` already declares them once |
| `#[from_ref(via = …)]` to lend a value computed from a field | Hides a clone and a call in an attribute; a field built in `router` is plain code |
| Request extensions for the `AuthService` | `AGENTS.md` forbids `Extension` for infrastructure: missing state would fail at runtime instead of at compile time |

## Consequences

- A module's state is the struct and one derive; adding a value for the handlers is one field.
- The compiler still checks that each handler's `State<T>` and `CurrentUser<U>` find their field: a missing one is the same `Handler` trait error as before (see «Compilation errors» in the components guide).
