# 0012 — A listing's keyset specification declared once

- **Status:** accepted
- **Date:** 2026-12-06
- **Affected guides:** [pagination](../pagination.md)

## Context

Each listing wrote four items by hand: the sort enum (`Id`, `FirstName`, …), the position enum with one variant per sort (`FirstName { value: String, id: Uuid }`), the unit struct implementing `PaginationSpec`, and the `PageQuery` alias. `position` and `position_matches` were two `match`es repeating the same pairing of sort and position variants, and the serde attributes (`tag = "field"`, `snake_case`, `deny_unknown_fields`) that fix the cursor format were copied in every module. Adding a sortable field meant editing four places that only agreed by convention; a missing arm in `position_matches` (`matches!` with `|`) compiled and made every cursor of that order invalid.

The derive was planned for `wernyx-resource`, but it is not a resource convention: the users listing, whose use cases are hand-written, has the same four items. By decision 0010, what an application writing every handler by hand would also want belongs in the core.

## Decision

1. **`wernyx::keyset!`** takes the specification's name, the row type, the `RESOURCE`, the filters type, the id type and the sortable fields with their types, and generates the sort enum, the position enum, the `PaginationSpec` implementation and the `PageQuery` alias.
2. **Names by convention.** The name ends in `Pagination`; its prefix names the rest (`ProductSort`, `ProductPosition`, `ProductListQuery`). The variants are the fields in PascalCase and their JSON names are the fields' names.
3. **Same formats as the hand-written items.** The sort serializes as the field's name and has no description (its parameter describes it); the position is `{"field": …, "value": …, "id": …}` and closed. Cursors and contracts of a listing that adopts it do not change, which `tests/keyset.rs` pins and the example's contract snapshots confirm.
4. **Types are stated and checked.** A function-like macro cannot see the row's fields, so each sortable field states its type; `position` copies `row.<field>` as that type, and a missing field or another type is a compile error at the field's declaration.
5. **`id` is always the default sort and the tiebreaker**, so it is not listed with the others. A different default order is not supported until a listing needs it.
6. `JsonSchema` is added to the sort only with the `mcp` feature, through a `macro_rules!` shim defined by wernyx per feature (a proc macro cannot see the features of the crate it expands for).

## Rejected alternatives

| Alternative | Why not |
|---|---|
| A derive on the row (`#[derive(Keyset)]` with `#[keyset(sort)]` on fields) | The row is the domain model and often the response DTO; its module would depend on the repository's filters type, and the pagination contract would leave `pagination.rs`. Stating the field types in the macro costs one word per field and the compiler checks it |
| Keep it in `wernyx-resource` | The users listing is not a resource convention; decision 0010's rule puts it here |
| Generic position (`Position<V>` with one value type for all sorts) | Mixed types (text and timestamps) need per-sort variants; a closed enum is what keeps the cursor typed |
| Naming every generated item in the macro | Four names to keep consistent by hand, the repetition this removes; the convention is documented and errors name the expected items |

As in decision 0009, the macro does not hide fields from a type the reader writes: everything it generates is a new item listed in its rustdoc, and the fields it is built from are declared in the call.

## Consequences

- A listing's specification is one declaration; adding a sortable field is one line there plus its SQL and index (the repository's exhaustive `match` on the sort fails until the query exists).
- `position_matches` cannot miss a variant.
- Hand-written specifications keep working; the trait is unchanged.
