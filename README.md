# Wernyx

Wernyx is a stack for applications with Rust (Axum) backends and Angular frontends. This repository holds its Rust libraries, in one Cargo workspace. Its crates keep the short `wx` prefix:

| Crate | What it is | Guides |
|---|---|---|
| [`wx-api`](crates/wx-api/README.md) | The generic core: configuration and resources, authentication (JWT/JWKS, Better Auth, Cognito), validation, pagination, errors, an OAuth-protected MCP server, observability, and HTTP/Lambda execution | [`crates/wx-api/docs`](crates/wx-api/docs/index.md), `wx_api::guides` |
| [`wx-resource`](crates/wx-resource/README.md) | Resource conventions on top of `wx-api`: one declaration for a REST operation and its MCP tool, CRUD of resources owned by the user, and their contract tests | [`crates/wx-resource/docs`](crates/wx-resource/docs/resources.md), `wx_resource::guides` |

`wx-api-macros` and `wx-resource-macros` hold their procedural macros; use them through the libraries' re-exports.

## Build an application

Start from [`wernyx-starter`](https://github.com/wixet-com/wernyx-starter): the template (a minimal working application), the reference application with every pattern, and the instructions for building an application, written for an agent. The Angular libraries are in [`wernyx-angular`](https://github.com/wixet-com/wernyx-angular).

The crates are not on crates.io yet, and no release is tagged. Take both from this repository at **the same** commit:

```toml
[dependencies]
wx-api = { git = "https://github.com/wixet-com/wernyx", rev = "<commit>", features = ["auth-better-auth-jwt", "mcp"] }
wx-resource = { git = "https://github.com/wixet-com/wernyx", rev = "<commit>" }
```

Once a release is tagged (`wx-api-v<version>`), `tag` can take the place of `rev`, again the same for both.

`wx-resource` depends on `wx-api` inside this workspace: from two different commits, cargo would build two copies of `wx-api` whose types do not match.

## Development

You need Rust (MSRV 1.89), `just`, and Docker for the PostgreSQL tests. Run `just hooks` once after cloning (authorship policy, see [CONTRIBUTING.md](CONTRIBUTING.md)).

```sh
just check                  # formatting, clippy and tests of every crate
just features               # every feature combination of each library (cargo-hack)
just docs                   # rustdoc and packaging of each library
just test-postgres 55419    # tests against a disposable PostgreSQL 18
just release-check wx-api   # everything, before tagging wx-api-v<version>
```

Each library has its own version, `CHANGELOG.md`, decision log (`docs/decisions/`) and tags (`wx-api-v*`, `wx-resource-v*`). The rules for working here are in [AGENTS.md](AGENTS.md); why the repository is laid out this way, in [decision 0019](crates/wx-api/docs/decisions/0019-libraries-in-one-workspace-applications-in-the-starter.md).

## License

Licensed under the [MIT license](LICENSE).

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this work by you shall be licensed as above, without any additional terms or conditions.
