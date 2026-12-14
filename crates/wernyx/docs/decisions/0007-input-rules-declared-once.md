# 0007 — Input rules declared once, documented by a macro

- **Status:** accepted
- **Date:** 2026-12-04
- **Affected guides:** [components](../components.md) («Input declared once»), [application structure](../application-structure.md)

## Context

Each input DTO wrote every rule twice: `#[validate(length(min = 1, max = 100))]` enforced it and `#[schema(min_length = 1, max_length = 100)]` (or `#[param(...)]`) documented it. Defaults were written three times: `#[serde(default = "default_page_limit")]` applied the value, the function held it, and `#[param(default = 20)]` documented a copy; enum defaults were documented as hand-written strings (`default = "desc"`). Nothing checked that the copies matched, so a changed limit or a renamed variant left the OpenAPI document describing a rule the API no longer applied.

## Decision

1. **`#[wernyx::dto]`**, an attribute placed above the `#[derive(...)]` of a `ToSchema` or `IntoParams` struct, adds to each field the `#[schema]`/`#[param]` items that its `#[validate]` and `#[serde(default)]` state: `length`, `range`, `email` and `url` become their OpenAPI constraints, and the documented default is the value the serde default produces (the function's result, or the type's `Default` value, serialized).
2. **Hand-written constraints are compile errors** under the macro (`min_length`, `max_length`, `min_items`, `max_items`, `minimum`, `maximum`, `exclusive_*`, `default`, and `format` when a validator provides it): either they repeat what is enforced, or they document something nothing enforces. Other items (`example`, `inline`, `value_type`, `pattern`) stay where they are.
3. **The macro is a separate `wernyx-macros` crate** in this repository's workspace, because procedural macros need a `proc-macro = true` crate. `wernyx` re-exports it, so applications neither declare it nor see its version.
4. The example application checks with an architecture test that every struct deriving `Validate` and `ToSchema`/`IntoParams` carries `#[wernyx::dto]`.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| Keep both attributes and check them in a test that compares the OpenAPI document with the validators | Detects drift instead of preventing it, and needs a test per DTO |
| A custom derive that replaces `Validate` and `ToSchema` | Has to reimplement or wrap both derives and their options; every utoipa or validator upgrade would touch it |
| Read the limits from constants (`max = MAX_NAME`) | utoipa only accepts literals, and a proc macro cannot evaluate a constant; the macro asks for a literal instead |
| A declarative macro (`macro_rules!`) | Cannot read and rewrite field attributes |

## Consequences

- One more crate in the workspace, built for every application (small: `syn`, `quote` and `proc-macro2`, which utoipa already pulls in).
- Limits must be numeric literals, and a container `#[serde(default)]` is rejected in favour of per-field defaults.
- `length` must be on a type the macro recognises as a string or a collection (`String`, `&str`, `Cow<str>`, `Vec`, sets, slices, arrays, optionally inside `Option`); otherwise it is a compile error asking for one of them.
- Validators without an OpenAPI equivalent (`custom`, `regex`, `non_control_character`) remain undocumented in the schema; the field's doc comment describes them.
