# 0015 — A change's fields may be left out, never `null`

- **Status:** accepted
- **Date:** 2026-12-07
- **Affected guides:** [components](../components.md)

## Context

A `PATCH` body is a struct of `Option` fields: a field left out keeps its value. `input::trim_some` also read `null` as `None`, so `{"description": null}` silently changed nothing, and both documents showed the field as `["string", "null"]`. A frontend generated from the contract (TypeScript) gets `description?: string | null`. The natural reading of `null` there is "clear the value", and an empty Angular form control is `null`. The server answered `200` without clearing it. MCP agents saw the same nullable schema, with `"default": null`.

## Decision

1. **A change's field may be absent, but not `null`.** `input::trim_some` (strings, trimmed) and `input::non_null` (any type) reject `null`, which answers `422` like any other invalid value. A field left out is still `None`, "keep the value".
2. **The schema comes from the deserializer.** On a field read with `trim_some` or `non_null`, `#[wx_api::dto]` adds `nullable = false` to its OpenAPI schema and, for each `JsonSchema` derive (also under `cfg_attr`), `schemars(with = "<inner type>")` without a `null` default. Both documents show an optional, non-nullable field with its rules. The macro rejects such a field unless it is an `Option` with `#[serde(default)]`, and rejects `nullable` written by hand.
3. **Clearing a value is explicit.** A resource with a value that can be cleared gets its own field or operation for it, decided per resource, not a meaning given to `null`.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| Keep `null` as "no change" and document it | The schema still says `string \| null`; generated clients and agents would keep reading `null` as "clear" |
| JSON Merge Patch (`null` clears the value) | Every `Option` field would need three states (`Option<Option<T>>`) and its SQL a third branch, also where the value cannot be cleared (a required name); add it per resource when clearing is a real feature |
| Mark the schema non-nullable but keep accepting `null` | The contract would lie: the server would accept a value it documents as invalid |
| A new `Patch<T>` type for the fields | Same result with more surface; `Option` plus the deserializer is what the repositories already take |

## Consequences

- A client that sent `null` to mean "no change" now gets `422`; it must leave the field out. This is breaking and is listed in the CHANGELOG.
- An optional field of a creation (`#[serde(default)] Option<T>` without these deserializers) is unchanged: `null` still means "none" there, and its schema stays nullable.
