# wx-resource

Resource conventions on top of [`wx-api`](../wx-api): one definition for a REST operation and its MCP tool.

`wx-api` provides the mechanisms every API needs (configuration, authentication, MCP authorization, errors, pagination, observability) and does not impose how resources are built. Most resources of the APIs built on it are pure CRUD owned by the user, and agents should reach the same operations through MCP, so each operation would otherwise be written twice. This crate holds the conventions that remove that repetition. They are one way of building an API, not the only one, which is why they are not in `wx-api` (its decision 0010): the core stays generic, and these conventions can change without breaking applications that do not use them.

- It uses only `wx-api`'s public API. A generic need found here goes into `wx-api` with its own decision record.
- It is optional: hand-written handlers and tools keep working, also in the same module.

## Contents

| Item | What it does |
|---|---|
| `resource!` | A resource owned by the user declared once: the CRUD operations it lists are generated and composed with its custom ones into one router and one set of MCP tools. Guide: `docs/resources.md` |
| `#[wx_resource::operation]` | An async function exposed as a REST handler and as an MCP tool, declared once. Guide: `docs/operations.md` |
| `singular::Singular` | The use cases of a resource with one item per user (a profile), keyed by the owner alone; `resource!` declares it `singular`. Guide: `docs/resources.md` |
| `crud::Crud`, `Owner`, `Scoped`, `ScopedIn` | The use cases of a resource owned by the user over one repository trait per operation, with the owner (and, nested in a parent, the parent) bound into SQL and cursors. Guide: `docs/crud.md` |
| `testing::OwnedResource` (`test-util`) | One test that checks an owned resource's ownership and authorization over all its operations and tools. Guide: `docs/testing.md` |

The keyset specification of listings and the router state went into `wx-api` instead (`wx_api::keyset!` and `#[derive(wx_api::FromRef)]`, its decisions 0012 and 0013): hand-written modules need them too.

## Use

`wx-resource` is a sibling repository of `wx-api` and `wx-api-example`:

```toml
[dependencies]
wx-api = { path = "../wx-api", features = ["mcp"] }
wx-resource = { path = "../wx-resource" }
schemars = { version = "1.2.3", features = ["uuid1"] }  # JSON schemas of tool input and output
utoipa = "6.0.0"                                         # used by the generated handlers
```

## Development

Run `just hooks` once after cloning (authorship policy, see `CONTRIBUTING.md`). `just check`, `just docs`, `just msrv` and `just deny` validate the crate; after a public change, also run `just check` in `../wx-api-example`, which uses it. GitHub Actions (`.github/workflows/ci.yml`) runs the same checks and `just authorship`, with wx-api checked out next to this repository; if wx-api is private, create a `WX_API_TOKEN` secret with read access to it, and select its branch or tag with the `WX_API_REF` variable.

## Versioning

Same rules as `wx-api` (semantic versioning, `0.x` minor for breaking changes, MSRV 1.89). Beyond the API, what an operation derives (input source, default status, tool kind, names) is part of the contract: changing it is breaking. `wx-resource` follows `wx-api`'s breaking changes like any application.

## License

Licensed under the [MIT license](LICENSE).
