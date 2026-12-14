# 0019 — The libraries share one workspace; applications live in `wernyx-starter`

- **Status:** accepted
- **Date:** 2026-12-10
- **Supersedes:** the repository layout of [0010](0010-resource-conventions-outside-the-core.md) (`wernyx-resource` "in its own repository"); the rest of 0010 stands.

## Context

The stack had grown to seven repositories: `wx-api` and `wx-resource` (Rust libraries), `wx-angular` (Angular libraries), `wx-api-example` and `wx-angular-example` (the reference application's backend and frontend), and two new attempts at a starting point for applications, a minimal backend template and a full-stack starter. There were more repositories for demos than for libraries, and each one checked out its siblings by path in CI.

- `wx-resource` builds only on `wx-api`'s public API (0010), but every change to that API had to be validated in another repository, and their CI checked out `wx-api` by branch.
- The template and the starter solved the same problem: give a person or an agent a verified place to start an application. The template was a working minimal application; the starter, an empty scaffold with a development environment and instructions for an agent.
- An agent building an application needs two things together: the golden path (a working starting point and a reference for every pattern, both verified by CI) and the instructions (how to work, in what order, when it is done).

## Decision

1. **One repository and one Cargo workspace for the Rust libraries**: `crates/wernyx`, `crates/wernyx-macros`, `crates/wernyx-resource` and `crates/wernyx-resource-macros`. `wernyx-resource`'s history is kept under its directory.
2. **Each library is released on its own**: its own version (shared with its macros crate), `CHANGELOG.md`, documentation and decision log, and tags `<crate>-v<version>`. The workspace shares the edition, the MSRV, the license and the checks. Each crate stays packageable on its own, so they can be published to crates.io later.
3. **Applications take both libraries from one commit** while they come from git: the same `tag` or `rev` for `wernyx` and `wernyx-resource`. `wernyx-resource` depends on `wernyx` by path inside the workspace; two commits would give two copies of `wernyx` with incompatible types.
4. **The Angular libraries keep their own repository** (`wernyx-angular`): another toolchain and package registry.
5. **`wernyx-starter` is the harness for building applications**: the instructions for an agent, the template (the golden path: a minimal working application, copied by `new-app`), and the reference application (backend and frontend) with every pattern. Its CI builds and tests the template and the reference application against pinned versions of the libraries. It replaces `wernyx-example`, `wx-angular-example`, the template and the starter.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| Everything in one repository, Rust and Angular libraries and applications | Mixes two toolchains and release cycles in one CI, and the libraries' history and issues with every application change; the harness is consumed differently (read by an agent, copied by `new-app`), not as a dependency |
| Keep `wernyx-resource` in its own repository | Every change to `wernyx`'s public API is validated in two repositories, with CI checking out a branch of the other |
| One version for the whole workspace | A breaking change in `wernyx-resource` would bump `wernyx` too, and the reverse |
| Keep the template and the starter apart | Two starting points for the same need, which drift apart; an agent would start from an empty scaffold instead of a verified application |

## Consequences

- A change to `wernyx` that breaks `wernyx-resource` fails in the same CI run.
- The libraries' tests no longer prove that an application still works: that is `wernyx-starter`'s CI, against the pinned commit. Updating the libraries in the starter is a change there.
- Until the crates are published, the "same commit for both" rule applies to every application; publishing removes it.
- The commits imported from `wernyx-resource` have new hashes.
