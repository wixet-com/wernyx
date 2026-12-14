# MCP server

The `mcp` feature adds a [Model Context Protocol](https://modelcontextprotocol.io) server at `/mcp`, inside the same API. With it, an agent (Claude, ChatGPT, an IDE…) can call application operations on behalf of a signed-in user. The application only writes tools; `wernyx` handles the protocol, OAuth discovery, token verification, the user and errors.

## Threat model

| Risk | Defence in `wernyx` |
|---|---|
| Anonymous access | Every request to `/mcp` requires a token: without one, `401` with the OAuth challenge. There are no public methods and no anonymous mode |
| A token from another service reused here | The token must have `aud` equal to `MCP_RESOURCE_URL` (RFC 8707), the same `iss` and JWKS as `.auth()`, and `typ: at+jwt` |
| A REST API token reused in MCP, or the other way round | `MCP_RESOURCE_URL` and `AUTH_AUDIENCE` must be different: startup fails if they match. Session tokens are not `at+jwt` |
| Machine token (`client_credentials`) | Rejected: `sub` must be a user, never the OAuth client |
| Token without permission for MCP | `403 insufficient_scope` if the `mcp:read` scope is missing |
| Token without permission to write | Write tools need `mcp:write` as well, which the user grants in the consent; without it, `403 insufficient_scope` so the client can ask for it, and the tool does not run |
| Identity without a local account | Resolved by the same `UserResolver` as the API; without a user, `403 account_not_linked` |
| The agent asks for another user's data | The tool receives the user from the token, never from the arguments. Arguments do not accept unknown fields: an invented `owner_id` is an error |
| A malicious website calls from the user's browser | `Origin` absent or included in `CORS_ALLOWED_ORIGINS`; otherwise, `403`. `Host` must be that of `MCP_RESOURCE_URL` (DNS rebinding) |
| Malicious or huge input | Maximum body of 1 MiB, schema without additional properties, validation with `validator` before the tool |
| Leaking details in errors | Same codes as the API (`not_found`, `validation_error`…), without received values or internal causes |
| Unwanted writes | Write tools are a separate kind (`Tool::write`), annotated as destructive unless declared otherwise so clients ask before running them; they call the same use cases as REST, and irreversible bulk operations are not exposed (see "Write tools") |

The model can make mistakes or be manipulated by the content it reads (*prompt injection*). That is why security does not depend on what the model decides: each tool can only see what the token's user could already see in the API.

## Tool design

A tool is a complete, useful task for an agent, not an endpoint. Exposing the REST API as is is not a good idea: the agent needs few operations, with clear names and descriptions, that return what it needs to decide.

- Few tools: typically "search/filter" and "get detail" per resource. One tool per endpoint overwhelms the model and makes it choose badly.
- The description explains what it does, what it returns and when to use it. It is what the model reads.
- Each tool calls a `UseCases` method, like a handler: same authorization and business rules. It never touches the repository.
- The owner always comes from the user (`Arc<U>`), never from the input.
- The input is a struct with `#[serde(deny_unknown_fields)]`, `JsonSchema` and `Validate`, normalized on deserialization, like an HTTP DTO. Without input, [`NoInput`](crate::mcp::NoInput).
- The output is a JSON object (`Serialize` + `JsonSchema`); a list is wrapped in a struct with `items`. It can reuse the API model if it matches deliberately.
- A listing tool takes the REST operation's [`ListQuery<Sort, Filters>`](crate::pagination::ListQuery) as its input and returns [`CursorPage<T>`](crate::pagination::CursorPage): with this feature they implement `JsonSchema`, `ListQuery` reads a JSON object with the same rules as a query string, and its schema lists the page and filter properties with their limits and defaults. The filters struct derives `JsonSchema` next to `IntoParams`; schemars reads the same `#[validate]` rules, so they are declared once for both.
- Errors are `ApplicationError`, which reach the agent with the same `code` as the API.

```rust,ignore
// features/whoami.rs: like a handler, but receives the user and the input already validated.
pub async fn tool<R: UserRepository>(
    use_cases: UseCases<R>,
    user: Arc<AppUser>,
    _input: NoInput,
) -> Result<AppUser, ApplicationError> {
    Ok(use_cases.me((*user).clone()))
}

// <module>/router.rs: the routes and the tools, from the same use cases.
pub fn endpoints<R: UserRepository>(
    repository: R,
    signer: CursorSigner,
    auth: AuthService<AppUser>,
) -> Endpoints<AppUser> {
    let use_cases = UseCases::new(repository, signer);
    let tools = Tools::new().tool(
        Tool::read_only(
            "whoami",
            "Returns the authenticated user in this application: id, email, and name.",
            use_cases.clone(),
            features::whoami::tool::<R>,
        )
        .title("Who am I"),
    );
    let router = OpenApiRouter::new()
        .routes(wernyx::routes!(features::whoami::handler::<R>))
        .with_state(UsersState { use_cases, auth });
    Endpoints::new(router, tools)
}
```

## Write tools

[`Tool::write`](crate::mcp::Tool::write) defines a tool that changes the user's data, with the same signature as `Tool::read_only`: it receives the token's user and validated input and calls the same use case as the REST operation, so authorization and business rules are the same. The kind of tool decides the rest:

| | `Tool::read_only` | `Tool::write` |
|---|---|---|
| Scopes | `mcp:read` | `mcp:read` and `mcp:write` |
| `readOnlyHint` | `true` | `false` |
| `destructiveHint` | `false` | `true`; `false` with `.additive()` |
| `idempotentHint` | `true` | `false`; `true` with `.idempotent()` |

`destructiveHint` and `idempotentHint` guide the client: a destructive tool is confirmed with the user before running, an idempotent one can be retried. The default is the cautious one; relax it only when it is true:

- `.additive()`: it only adds data and never overwrites or deletes existing data (create a product).
- `.idempotent()`: repeating it with the same arguments has no further effect (set the profile's name, delete a product by id).

```rust,ignore
Tools::new()
    .tool(Tool::read_only("search_products", "…", use_cases.clone(), features::search_products::tool))
    .tool(Tool::write("create_product", "…", use_cases.clone(), features::create_product::tool).additive())
    .tool(Tool::write("update_profile", "…", use_cases, features::update_profile::tool).idempotent())
```

What to expose: the operations an agent needs to finish a task for the user (create, edit, delete one record). Not account deletion, bulk deletions or other irreversible operations over many records: those stay where the user acts directly. A write tool's description says what changes, so the model and the user's confirmation see it.

With a token without `mcp:write` (the user did not grant it), the write tools are still listed. Calling one answers `403 insufficient_scope` with `scope="mcp:read mcp:write"` in the challenge, so the client can ask the user for that permission (step-up); the tool dispatch also refuses it, whatever reaches it, with an `isError` result `insufficient_scope`. See `docs/decisions/0011-mcp-write-tools.md`.

[`Endpoints::merge`](crate::mcp::Endpoints::merge) combines the routes and tools of several modules (`Tools::merge`, the tools alone). When the server is built, each tool is checked: a unique `snake_case` name of 1 to 64 characters; a non-empty description; input with `additionalProperties: false`; output of object type. A failure prevents startup.

## Composition

```rust,ignore
// main
wernyx::run(Components::new().database().cursors().auth().mcp(), bootstrap::build_app)

// build_app(resources: Resources<Database, Cursors, Auth, Mcp>)
let auth = resources.auth_service(user_repository.clone()).await?;
let (router, tools) = users::router::endpoints(user_repository.clone(), signer.clone(), auth.clone())
    .merge(products::router::endpoints(product_repository, signer, auth))
    .into_parts();
let mcp = resources.mcp(user_repository.clone(), tools).await?;
Ok(Application::from_router(wernyx::service_info!(), router).with_mcp(mcp))
```

`.mcp()` can only be declared after `.auth()`: it reuses its issuer and its JWKS (a single download and a shared cache), so the same Better Auth user is the same local user in the API and in MCP. `Resources::mcp` receives the same resolver as `auth_service`. `McpServer::instructions` adds general instructions for the model; the server announces the application's [`ServiceInfo`](crate::ServiceInfo) (its `Cargo.toml` name and version with [`service_info!`](crate::service_info)) as its `serverInfo`, the same as the OpenAPI `info`.

## Configuration

| Variable | Value |
|---|---|
| `MCP_RESOURCE_URL` | Required with `.mcp()`. Exact public URL of the endpoint, in canonical form: `https://<host>/mcp` (`http` only on `localhost`/loopback), lowercase host, no default port, trailing slash, user, query or fragment. It is the audience (`aud`) of the tokens and must be different from `AUTH_AUDIENCE` |
| `CORS_ALLOWED_ORIGINS` | The same origins are allowed to call `/mcp` from a browser. If unset, only clients that are not browsers |

Requires a JWT verifier (`auth-jwt`, `auth-better-auth-jwt` or `auth-cognito`). The `mcp` feature does not enable one by itself, so as not to change the compiled providers.

Endpoints it adds:

| Route | Purpose |
|---|---|
| `POST /mcp` | MCP JSON-RPC. No sessions or SSE: each request is independent and receives JSON, also in Lambda. Supports protocol 2026-07-28 (without `initialize`, with `server/discover`) and earlier ones with `initialize` |
| `GET /.well-known/oauth-protected-resource/mcp` | Protected resource metadata (RFC 9728): `resource`, `authorization_servers` (the `AUTH_ISSUER`), `scopes_supported`: `["mcp:read"]`, plus `"mcp:write"` if any tool writes. Public |
| `GET /.well-known/oauth-protected-resource` | The same, for clients that do not append the path |

## Authorization flow

1. The client calls `/mcp` without a token and receives `401` with `WWW-Authenticate: Bearer resource_metadata="…/.well-known/oauth-protected-resource/mcp", scope="mcp:read"` (`scope="mcp:read mcp:write"` if any tool writes).
2. It reads the metadata and discovers the authorization server (`AUTH_ISSUER`) and its endpoints (RFC 8414).
3. It identifies itself as an OAuth client (Client ID Metadata Document or prior registration) and opens the browser: the user signs in and consents.
4. It obtains an access token with PKCE and `resource=<MCP_RESOURCE_URL>`: an `at+jwt` JWT with `aud` equal to the resource, `scope` with `mcp:read` (and `mcp:write` if the user allowed it) and the user's `sub`.
5. It repeats the call with `Authorization: Bearer <token>`. `wernyx` verifies the token, hydrates the user and runs the tool.

Authorization error responses are JSON in the common format: `401 unauthorized` (with `error="invalid_token"` in the challenge if there was a token), `403 insufficient_scope`, `403 forbidden` (no local user), `403 host_not_allowed`, `403 origin_not_allowed` and `503` if the JWKS is unavailable.

## Authorization server with Better Auth

Better Auth acts as an OAuth 2.1 server with `@better-auth/oauth-provider`. This configuration has been tested end to end with version 1.7.29: discovery, registration, login, consent, PKCE, token, `tools/call` and rejections.

- The `jwt()` and `oauthProvider()` plugins, plus `cimd()` (`@better-auth/cimd`, profile `mcp-2026-07-28`) so that MCP clients identify themselves with the URL of their metadata document, without open dynamic registration. In Node, `fetchClientMetadataResource` from `@better-auth/cimd/node` (includes SSRF protection) and `isMetadataDocumentUrlAllowed` as the list of allowed hosts.
- An explicit `jwt({ jwt: { issuer } })`, equal to `AUTH_ISSUER`: that way session JWTs and OAuth access tokens share issuer and JWKS, and the same `sub` is the same local user.
- `MCP_RESOURCE_URL` in the provider's `resources` (replaces `validAudiences`, removed in 1.7) and in `clientRegistrationDefaultResources`. The access token is only a JWT if the request carries `resource` and the `jwt` plugin is active; otherwise it is opaque and `wernyx` rejects it.
- The `mcp:read` scope in `scopes`, allowed for that resource, and `mcp:write` if the application has write tools. The consent page shows both, so the user decides whether agents may change data.
- `customAccessTokenClaims` with the user's `name` and `email`: the access token does not include them by default, and without them a new identity cannot sign up from MCP (an already linked one works).
- `loginPage` and `consentPage`: custom pages. Better Auth opens them with the signed authorization request in the query (`sig`). The login page calls `POST /sign-in/email` with `oauth_query` equal to that query, and the consent page calls `POST /oauth2/consent` with `accept` and `oauth_query`. Both respond `{ redirect, url }` to continue the flow. Serve them with `frame-ancestors 'none'` to prevent *clickjacking* of the consent.
- `clientRegistrationDefaultApplicationType: "infer"` if dynamic registration is allowed: native MCP clients with a loopback callback (`http://127.0.0.1:<port>`) do not send `application_type` and, with the default value (`web`), are rejected.
- `grantTypes: ["authorization_code", "refresh_token"]`, without `client_credentials`.
- RFC 8414 metadata: clients request it at `<issuer origin>/.well-known/oauth-authorization-server` plus the issuer path, if it has one (with issuer `https://auth.example.com/api/auth`, at `https://auth.example.com/.well-known/oauth-authorization-server/api/auth`). That path is outside the `basePath` of the Better Auth handler: mount it with `oauthProviderAuthServerMetadata`, and `/.well-known/openid-configuration` with `oauthProviderOpenIdConfigMetadata`.
- Do not enable `allowUnauthenticatedClientRegistration` outside local development: anyone could register clients (although each token still requires login and consent).
- CORS without credentials and from any origin only on the endpoints for OAuth clients (`token`, `register`, `revoke`, JWKS and metadata), in case the MCP client runs in a browser.
- The `jwt` plugin keys determine the algorithm: with EdDSA (the default) use `AUTH_PROVIDER=better-auth-jwt`; with RS256, `AUTH_PROVIDER=jwt` and `AUTH_JWT_ALGORITHM=RS256`.

With Cognito, clients must be registered beforehand and *resource indicators* depend on the Managed Login plan; check that the `aud` of the access token is the resource before using it.

## Testing

[`mcp::testing`](crate::mcp::testing) (features `mcp` and `test-util`) tests tools through the full server, replacing only token verification: authorization, rmcp, validation and error translation are the production ones.

```rust,ignore
let tools = users::router::endpoints(repository, signer, auth::testing::anonymous()).into_tools();
let client = McpTestClient::authenticated(user, tools);
let output = client.call_tool("whoami", json!({})).await;
assert!(!output.is_error);
assert_eq!(output.content["id"], json!(user_id));
```

For each tool, test the result with the token's user, that the arguments cannot choose another owner (unknown field → `invalid_arguments`), and the validation and business errors. `testing::TOKEN` has `mcp:read` and `mcp:write`; `testing::READ_ONLY_TOKEN` only `mcp:read`, to check that a write tool is refused. `McpTestClient::unlinked` and `testing::request` cover authorization rejections.

For a manual test against the real issuer, MCP Inspector (`npx @modelcontextprotocol/inspector`) with the `MCP_RESOURCE_URL` URL follows the full OAuth flow.

## Metrics

The core records `mcp.server.operation.duration` (histogram, seconds; OpenTelemetry semantic conventions for MCP) for each `tools/call` of a registered tool, with `mcp.method.name="tools/call"`, `gen_ai.tool.name` and, if it fails, `error.type` (`invalid_arguments`, `validation_error`, `not_found`, `forbidden`, `insufficient_scope`, `conflict`, `invalid_cursor`, `service_unavailable`, `internal_error`). An unknown tool is not recorded: its name is chosen by the client. Requests to `/mcp` also appear in the HTTP metrics. See [`guides::metrics`](crate::guides::metrics).
