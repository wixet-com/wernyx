# MCP server

The `mcp` feature adds a [Model Context Protocol](https://modelcontextprotocol.io) server at `/mcp`, inside the same API. With it, an agent (Claude, ChatGPT, an IDE…) can call application operations on behalf of a signed-in user. The application only writes tools; `wx_api` handles the protocol, OAuth discovery, token verification, the user and errors.

## Threat model

| Risk | Defence in `wx_api` |
|---|---|
| Anonymous access | Every request to `/mcp` requires a token: without one, `401` with the OAuth challenge. There are no public methods and no anonymous mode |
| A token from another service reused here | The token must have `aud` equal to `MCP_RESOURCE_URL` (RFC 8707), the same `iss` and JWKS as `.auth()`, and `typ: at+jwt` |
| A REST API token reused in MCP, or the other way round | `MCP_RESOURCE_URL` and `AUTH_AUDIENCE` must be different: startup fails if they match. Session tokens are not `at+jwt` |
| Machine token (`client_credentials`) | Rejected: `sub` must be a user, never the OAuth client |
| Token without permission for MCP | `403 insufficient_scope` if the `mcp:read` scope is missing |
| Identity without a local account | Resolved by the same `UserResolver` as the API; without a user, `403` |
| The agent asks for another user's data | The tool receives the user from the token, never from the arguments. Arguments do not accept unknown fields: an invented `owner_id` is an error |
| A malicious website calls from the user's browser | `Origin` absent or included in `CORS_ALLOWED_ORIGINS`; otherwise, `403`. `Host` must be that of `MCP_RESOURCE_URL` (DNS rebinding) |
| Malicious or huge input | Maximum body of 1 MiB, schema without additional properties, validation with `validator` before the tool |
| Leaking details in errors | Same codes as the API (`not_found`, `validation_error`…), without received values or internal causes |
| Unwanted writes | Only read tools exist (`Tool::read_only`), annotated as such |

The model can make mistakes or be manipulated by the content it reads (*prompt injection*). That is why security does not depend on what the model decides: each tool can only see what the token's user could already see in the API.

## Tool design

A tool is a complete, useful task for an agent, not an endpoint. Exposing the REST API as is is not a good idea: the agent needs few operations, with clear names and descriptions, that return what it needs to decide.

- Few tools: typically «search/filter» and «get detail» per resource. One tool per endpoint overwhelms the model and makes it choose badly.
- The description explains what it does, what it returns and when to use it. It is what the model reads.
- Each tool calls a `UseCases` method, like a handler: same authorization and business rules. It never touches the repository.
- The owner always comes from the user (`Arc<U>`), never from the input.
- The input is a struct with `#[serde(deny_unknown_fields)]`, `JsonSchema` and `Validate`, normalized on deserialization, like an HTTP DTO. Without input, [`NoInput`](crate::mcp::NoInput).
- The output is a JSON object (`Serialize` + `JsonSchema`); a list is wrapped in a struct with `items`. It can reuse the API model if it matches deliberately.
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

// <module>/mcp.rs: composes the module's tools, as router.rs composes the handlers.
pub fn tools<R: UserRepository>(repository: R, signer: CursorSigner) -> Tools<AppUser> {
    Tools::new().tool(
        Tool::read_only(
            "whoami",
            "Returns the authenticated user in this application: id, email, and name.",
            UseCases::new(repository, signer),
            features::whoami::tool::<R>,
        )
        .title("Who am I"),
    )
}
```

`Tools::merge` combines those of several modules. When the server is built, each tool is checked: a unique `snake_case` name of 1 to 64 characters; a non-empty description; input with `additionalProperties: false`; output of object type. A failure prevents startup.

## Composition

```rust,ignore
// main
wx_api::run(Components::new().database().cursors().auth().mcp(), bootstrap::build_app)

// build_app(resources: Resources<Database, Cursors, Auth, Mcp>)
let auth = resources.auth_service(user_repository.clone()).await?;
let tools = users::mcp::tools(user_repository.clone(), signer.clone());
let mcp = resources
    .mcp(user_repository.clone(), tools)
    .await?
    .named(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
Ok(Application::new(router, openapi).with_mcp(mcp))
```

`.mcp()` can only be declared after `.auth()`: it reuses its issuer and its JWKS (a single download and a shared cache), so the same Better Auth user is the same local user in the API and in MCP. `Resources::mcp` receives the same resolver as `auth_service`. `McpServer::instructions` adds general instructions for the model.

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
| `GET /.well-known/oauth-protected-resource/mcp` | Protected resource metadata (RFC 9728): `resource`, `authorization_servers` (the `AUTH_ISSUER`), `scopes_supported: ["mcp:read"]`. Public |
| `GET /.well-known/oauth-protected-resource` | The same, for clients that do not append the path |

## Authorization flow

1. The client calls `/mcp` without a token and receives `401` with `WWW-Authenticate: Bearer resource_metadata="…/.well-known/oauth-protected-resource/mcp", scope="mcp:read"`.
2. It reads the metadata and discovers the authorization server (`AUTH_ISSUER`) and its endpoints (RFC 8414).
3. It identifies itself as an OAuth client (Client ID Metadata Document or prior registration) and opens the browser: the user signs in and consents.
4. It obtains an access token with PKCE and `resource=<MCP_RESOURCE_URL>`: an `at+jwt` JWT with `aud` equal to the resource, `scope` with `mcp:read` and the user's `sub`.
5. It repeats the call with `Authorization: Bearer <token>`. `wx_api` verifies the token, hydrates the user and runs the tool.

Authorization error responses are JSON in the common format: `401 unauthorized` (with `error="invalid_token"` in the challenge if there was a token), `403 insufficient_scope`, `403 forbidden` (no local user), `403 host_not_allowed`, `403 origin_not_allowed` and `503` if the JWKS is unavailable.

## Authorization server with Better Auth

Better Auth acts as an OAuth 2.1 server with `@better-auth/oauth-provider`. This configuration has been tested end to end with version 1.7.29: discovery, registration, login, consent, PKCE, token, `tools/call` and rejections.

- The `jwt()` and `oauthProvider()` plugins, plus `cimd()` (`@better-auth/cimd`, profile `mcp-2026-07-28`) so that MCP clients identify themselves with the URL of their metadata document, without open dynamic registration. In Node, `fetchClientMetadataResource` from `@better-auth/cimd/node` (includes SSRF protection) and `isMetadataDocumentUrlAllowed` as the list of allowed hosts.
- An explicit `jwt({ jwt: { issuer } })`, equal to `AUTH_ISSUER`: that way session JWTs and OAuth access tokens share issuer and JWKS, and the same `sub` is the same local user.
- `MCP_RESOURCE_URL` in the provider's `resources` (replaces `validAudiences`, removed in 1.7) and in `clientRegistrationDefaultResources`. The access token is only a JWT if the request carries `resource` and the `jwt` plugin is active; otherwise it is opaque and `wx_api` rejects it.
- The `mcp:read` scope in `scopes`, allowed for that resource.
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
let client = McpTestClient::authenticated(user, users::mcp::tools(repository, signer));
let output = client.call_tool("whoami", json!({})).await;
assert!(!output.is_error);
assert_eq!(output.content["id"], json!(user_id));
```

For each tool, test the result with the token's user, that the arguments cannot choose another owner (unknown field → `invalid_arguments`), and the validation and business errors. `McpTestClient::unlinked` and `testing::request` cover authorization rejections.

For a manual test against the real issuer, MCP Inspector (`npx @modelcontextprotocol/inspector`) with the `MCP_RESOURCE_URL` URL follows the full OAuth flow.

## Metrics

The core records `mcp.server.operation.duration` (histogram, seconds; OpenTelemetry semantic conventions for MCP) for each `tools/call` of a registered tool, with `mcp.method.name="tools/call"`, `gen_ai.tool.name` and, if it fails, `error.type` (`invalid_arguments`, `validation_error`, `not_found`, `forbidden`, `conflict`, `invalid_cursor`, `service_unavailable`, `internal_error`). An unknown tool is not recorded: its name is chosen by the client. Requests to `/mcp` also appear in the HTTP metrics. See [`guides::metrics`](crate::guides::metrics).
