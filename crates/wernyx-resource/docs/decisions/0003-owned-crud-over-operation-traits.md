# 0003 — Owned CRUD over one repository trait per operation

- **Status:** accepted
- **Date:** 2026-12-06
- **Affected guides:** [CRUD](../crud.md)

## Context

Most resources of the APIs built on `wernyx` are pure CRUD owned by the user. With `#[wernyx_resource::operation]` each operation is one function, but its use case was still hand-written for every resource: call the repository with the user's id, turn `None` or `false` into `NotFound`, build the `PageQuery` with the owner in the filters and turn the rows into a page. Those methods were the same in every module, and each one could get the owner wrong: the owner was a `Uuid`, like the ids in the path, so passing the path's id as the owner compiled. Listing filters carried a `user_id` field that every module had to remember to fill from the user and never from the client.

The persistence of the user's APIs is Cornucopia: SQL checked against the schema at generation time, with no ORM.

## Decision

1. **`Owner` is built only from the authenticated user.** `Owner::of(&user)` takes an `AuthenticatedUser`; there is no `From<Uuid>`, no public constructor from an id and no `Deserialize`. Repositories and use cases take `Owner`, so a value from the request cannot become one (a compile error, tested with a `compile_fail` doctest).
2. **One repository trait per operation.** `Resource` names the item; `Create`, `Get`, `Update`, `Delete` and `List` are separate traits, each with the owner as an argument and `Option`/`bool` for "not found or not yours". A resource implements the ones it has, with its own SQL.
3. **`Crud<R>` is the generic use case.** One method per trait, available only when `R` implements it, mapping `None`/`false` to `NotFound` and building signed pages. It is the state of the generated operations; the module's `UseCases` holds it for rules beyond ownership.
4. **The owner is bound into the cursor.** A listing's filters are `Scoped<F>`: the owner plus the client's filters. `Crud::list` builds it from the `Owner`, so the cursor carries the owner and is rejected for another user, without a `user_id` in the module's filters. `Scoped` deserializes only to compare a signed cursor with the current request.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| An ORM or SQL builder generating the CRUD statements | Gives up Cornucopia's schema-checked SQL and the stable-plan listing template; the statements are short, and the repetition was in the use cases, not in the SQL |
| One `CrudRepository` trait with every operation | A resource without `delete` (or without `update`) would implement methods that must fail; per-operation traits make what exists a compile-time fact |
| `Owner` as a `Uuid` alias or with `From<Uuid>` | The mistake it prevents (passing the path's id as the owner) would compile again |
| `Deserialize` for `Owner` | A DTO or a tool input could then carry an owner; the cursor's copy is checked through `Scoped`'s own deserialization instead |
| Keep `user_id` in each module's filters | Every module must remember to fill it from the user; `Scoped` does it once |
| Generic `Crud` in `wernyx` | It is a convention for owned resources, not something every API needs (`wernyx`'s decision 0010) |

## Consequences

- A pure CRUD module writes the repository's SQL and one line per operation (`crud.get(Owner::of(&*user), id)`); there are no CRUD use-case methods to write or test per module.
- Passing a path or body id where the owner is expected does not compile.
- Ownership through a parent or shared between users is not covered; such resources keep hand-written use cases until a record extends this one.
- A repository trait method changes shape (owner type, `Option`/`bool`): applications implement the traits, so changing them is breaking.
