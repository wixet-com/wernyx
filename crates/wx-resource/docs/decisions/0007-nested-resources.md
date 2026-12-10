# 0007 — Nested collections: shallow, owned twice, restricted

- **Status:** accepted
- **Date:** 2026-12-08
- **Affected guides:** [Resources](../resources.md), [CRUD](../crud.md), [Testing](../testing.md)

## Context

Some items only exist inside another of the user's items: a product's variants, a folder's tasks. Clients list and create them from the parent (`/products/{product_id}/variants`), and agents need the same through MCP. Written by hand, each module repeated the same checks: that the parent exists and is the user's, that a cursor of one parent is not used under another, and what to do when the parent is deleted while it has children. A mistake in any of them leaks another user's data or deletes data nobody named.

## Decision

1. **`resource!` takes `parent: "/products/{product_id}"`.** `list` and `create` are under it; `get`, `update` and `delete` stay at `path/{id}` (`/variants/{id}`): **shallow nesting**. The item's id already names it, so the parent in its route would be a second key to check and to keep consistent. The parent's path ends with its only parameter, named `<noun>_id`, which names it in the default texts.
2. **The child is owned twice.** It has its own owner column, so its item operations are the ordinary owner-scoped `Get`, `Update` and `Delete`, without a join. A composite foreign key `(parent_id, user_id) → parent (id, user_id)` guarantees in the database that the child's owner is the parent's.
3. **A parent that is not the user's is `404`.** `CreateIn::create_in` and `ListIn::list_in` return `None` when the parent is missing or another owner's, and `Crud` answers `404 not_found`, the same as a missing item. The create checks it in its own statement (`INSERT … SELECT … WHERE EXISTS`), so there is no window between check and insert. The listing distinguishes an empty parent (`[]`) from a foreign one (`404`).
4. **Cursors are bound to the owner and the parent** (`ScopedIn<F>`): a cursor of one parent is rejected under another (`400`).
5. **Deleting a parent with children is `409 in_use`.** The foreign key restricts deletion; the parent's repository answers `crud::InUse` when the delete breaks a reference, `Crud::delete` returns it as a conflict, and `delete(in_use)` documents it. The client deletes the children first. Deleting the user's account deletes the children before the parents, in one transaction of the module that owns both tables.
6. **The tools take the parent's id next to their input**: `{"product_id": …, "query": {…}}` and `{"product_id": …, "variant": {…}}`, a closed object as for any path parameter (0002).
7. **`OwnedResource::parent(owner, other)`** checks the nested contract: `404` under the other user's parent and a missing one, over REST and MCP, the parent's id rejected in bodies, and the owner's cursor rejected under another parent.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| Full nesting (`/products/{product_id}/variants/{id}` for every operation) | A second key for an item that already has one: every query must check both and agree on what a mismatch answers. It can be added later as an option without changing shallow routes |
| Ownership only through the parent (no owner column on the child) | Every item operation would need a join to the parent to be scoped; a forgotten join leaks. The composite foreign key keeps the owner column honest |
| `ON DELETE CASCADE` from the parent | Deleting a product would silently delete its variants; the API deletes only what the client names. An application that wants it writes the delete as a custom operation |
| `403` for another user's parent | Tells the caller that the id exists; owned items answer `404` (0003) |
| An empty page for a foreign or missing parent | Indistinguishable from an empty parent; a client could not tell a typo from no children |
| A generic `in_use` text in each application | The same conflict in every application with the same meaning; one `ConflictCode` keeps the code and its documentation in one place |

## Consequences

- A nested collection is one declaration, two more repository traits and its table with a composite foreign key; the parent's table gets a unique `(id, user_id)`.
- The parent's delete can now answer `409`: declaring `delete(in_use)` on an existing resource adds a response to its contract (additive).
- Changing what a nested collection derives (routes, names, statuses, tool input shape) changes the contract of every application that uses it and is breaking.
