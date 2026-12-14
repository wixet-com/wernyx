# 0006 — A singular resource: one item per user, keyed by the user

- **Status:** accepted
- **Date:** 2026-12-08
- **Affected guides:** [Resources](../resources.md)

## Context

Some resources have at most one item per user: a profile, notification settings, a subscription. Their natural API has no id (`GET /me/profile`, `PATCH /me/profile`), and they are often partial: a profile created with the account is read and changed, but not created or deleted through the API. As a collection (0005) they would need a meaningless `{id}`, a listing of one item, and a second lookup to find the user's id. The case "the user has no item" must be explicit: the API answers `404`, it does not invent an empty item.

## Decision

1. **`resource!` takes `singular`** (`pub singular ProfileResource<R>: Profile { path: "/me/profile", … }`). Its operations are at the path itself: `get` (`GET`), `create(I)` (`POST`, `201`), `update(I)` (`PATCH`) and `delete` (`DELETE`, `204`), any subset. `list` is rejected.
2. **The user is the only key.** The repository traits of `wernyx_resource::singular` (`Get`, `Create`, `Update`, `Delete`) take the `Owner` and no id, over the same `Resource` as a collection. No input names an item or an owner, so another user's item cannot be addressed at all.
3. **Missing and existing are answered, not hidden.** `get`, `update` and `delete` answer `404 not_found` when the user has no item. `create` answers `409 already_exists` (`singular::AlreadyExists`, a `ConflictCode`) when the user has one; the repository creates in one statement that adds nothing when an item exists, on a table where the owner is unique, so concurrent creates make one item.
4. **The operations are named after the item** (`get_profile`, tag `Profile`), as a collection's item operations are. The resource's name is the type of `router` and `tools`; it must differ from the item's name, which it would hide in the module, and the macro says so.
5. **`Singular<R>`** holds the use cases and **`SingularState`** is the default state, as `Crud` and `ResourceState` for collections.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| A collection whose id is the user's id (`/profiles/{user_id}`) | The id would be input naming an owner, which ownership forbids (0003); the check would move into every query |
| `get` returning an empty or default item when there is none | Hides whether the item exists; a client could not tell a new user from one with empty values. Agreed: `404` |
| `PUT` as create-or-replace (upsert) | Mixes two operations with different MCP kinds (additive and destructive) in one tool; an application that wants it writes it as a custom operation |
| Methods on `Crud` without an id | Same names as the collection's methods with other arguments; a separate type keeps both readable and lets a repository implement both families |
| Naming the operations after the resource (`get_profile_resource`) | The item is the noun clients and agents see; collections already name their item operations after it |
| A contract kit like `OwnedResource` for singular resources | Without an id there is nothing to forge or to reach across users; `assert_user_required` covers authentication and the module's tests cover the rest |

## Consequences

- A profile is one declaration, its DTOs, its repository (two or four SQL statements) and its table with a unique owner.
- `#[wernyx_resource::operation]`'s `conflict` takes a `ConflictCode` type instead of a text, so the `409` documents the codes the operation returns; `wernyx` already required that.
- Changing what a singular resource derives (paths, names, statuses, kinds) changes the contract of every application that uses it and is breaking.
