# 0020 — The crates are named after the stack: `wernyx` and `wernyx-resource`

- **Status:** accepted
- **Date:** 2026-12-14

## Context

The stack and its repositories are named Wernyx (`wernyx`, `wernyx-angular`, `wernyx-starter`; [0019](0019-libraries-in-one-workspace-applications-in-the-starter.md)), but the crates kept the names from before: `wx-api`, `wx-api-macros`, `wx-resource` and `wx-resource-macros`, imported as `wx_api` and `wx_resource`. A reader met two names for one thing: the repository `wernyx` holds the crate `wx-api`, and an application's `Cargo.toml` declares `wx-api` from `github.com/wixet-com/wernyx`. Nothing has been published or tagged yet, so renaming costs no published version.

## Decision

1. **The core is `wernyx`**, imported as `wernyx` (`wernyx::run`, `#[wernyx::endpoint]`, `wernyx::guides`), and its macros crate is `wernyx-macros`. **The resource conventions are `wernyx-resource`** (`wernyx_resource`), with `wernyx-resource-macros`.
2. **Tags are `wernyx-v<version>` and `wernyx-resource-v<version>`**; the rule `<crate>-v<version>` stays.
3. **Every name the core shows takes the new one**: the runtime variable is `WERNYX_RUNTIME`, the instrumentation scope of metrics and traces is `wernyx`, the `tracing` target is `wernyx` (it follows the crate name) and cursors are signed under the `wernyx.pagination.cursor.v1.` domain.
4. **Earlier records use the new names** for code, paths and crates, so they can be read against today's code. The context of 0019 keeps the repository names it describes, as they were then.
5. **The Angular libraries keep the `wx` prefix** in selectors, classes and CSS variables; their packages are already `@wernyx/*`. They are another repository and are not covered by this record.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| Keep `wx-api` and `wx-resource` | Two names for one thing in every application's `Cargo.toml`, imports and documentation; `wx` does not say what it belongs to |
| `wernyx-api` for the core | Longer imports (`wernyx_api::`) for the crate every application uses; the core is the stack's main crate and takes its name |
| Rename the crates and keep `WX_RUNTIME`, the scope and the cursor domain | Keeps the old name in configuration and dashboards, where it is most visible; nothing is published, so changing them now costs only the cursors already issued |

## Consequences

- An application changes its `Cargo.toml` (`wernyx = { git = … }` instead of `wx-api = …`), its imports (`wernyx::` instead of `wx_api::`), `WX_RUNTIME` to `WERNYX_RUNTIME` and `RUST_LOG` targets. `wernyx-starter` does it in the same change that takes this commit.
- Cursors issued before the rename answer `400 invalid_cursor`; clients start the listing again from the first page.
- Dashboards or alerts that filter by the `wx-api` instrumentation scope filter by `wernyx`.
