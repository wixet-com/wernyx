<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)"
            srcset="assets/icon-dark.svg">
    <source media="(prefers-color-scheme: light)"
            srcset="assets/icon-light.svg">
    <img alt="Wernyx"
         src="assets/icon-light.svg"
         width="120">
  </picture>
</p>

<h1 align="center">Wernyx</h1>

Wernyx is a stack for applications with Rust (Axum) backends and Angular frontends. This repository holds its Rust libraries, in one Cargo workspace:

- [`wernyx`](crates/wernyx/README.md): the core: configuration, authentication, validation, pagination, errors, an OAuth-protected MCP server, observability and HTTP/Lambda execution.
- [`wernyx-resource`](crates/wernyx-resource/README.md): optional conventions on top of it: one declaration for a REST operation and its MCP tool, and CRUD of resources owned by the user.

## Build an application

Start from [`wernyx-starter`](https://github.com/wixet-com/wernyx-starter): the template (a minimal working application), the reference application with every pattern, and the instructions for building an application, written for people and coding agents. The Angular libraries are in [`wernyx-angular`](https://github.com/wixet-com/wernyx-angular).

The crates are not on crates.io yet, and no release is tagged. Take both from this repository at **the same** commit:

```toml
[dependencies]
wernyx = { git = "https://github.com/wixet-com/wernyx", rev = "<commit>", features = ["auth-better-auth-jwt", "mcp"] }
wernyx-resource = { git = "https://github.com/wixet-com/wernyx", rev = "<commit>" }
```

Once releases are tagged, both dependencies can use one tag instead of `rev` (for example `tag = "wernyx-v0.2.0"` on both lines): the `wernyx-resource` you get is the one in that commit.

`wernyx-resource` depends on `wernyx` inside this workspace: from two different commits, cargo would build two copies of `wernyx` whose types do not match.

## Development

You need Rust (MSRV 1.89), `just`, Docker for the PostgreSQL tests, and cargo-hack, cargo-semver-checks and cargo-deny for the release checks. Run `just hooks` once after cloning (authorship policy, see [CONTRIBUTING.md](CONTRIBUTING.md)).

```sh
just check                  # formatting, clippy and tests of every crate
just features               # every feature combination of each library (cargo-hack)
just docs                   # rustdoc and packaging of each library
just test-postgres 55419    # tests against a disposable PostgreSQL 18
just release-check wernyx   # everything, before tagging wernyx-v<version>
```

Each library has its own version, `CHANGELOG.md`, decision log (`docs/decisions/`) and tags (`wernyx-v*`, `wernyx-resource-v*`). The rules for working here are in [AGENTS.md](AGENTS.md); why the repository is laid out this way, in [decision 0019](crates/wernyx/docs/decisions/0019-libraries-in-one-workspace-applications-in-the-starter.md).

## License

Licensed under the [MIT license](LICENSE).

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this work by you shall be licensed as above, without any additional terms or conditions.
