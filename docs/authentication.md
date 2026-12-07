# Authentication and identity

## Contracts

```text
AuthenticationProvider → AuthIdentity → UserResolver → CurrentUser<User>
```

- `AuthenticatedUser` requires `id() -> Uuid` and `email() -> &str`, plus `Clone + Send + Sync + 'static`. It does not define roles, tenants or verified email.
- `AuthIdentity` contains issuer, subject and an optional profile, and is only built with `AuthIdentity::new`, which validates issuer and subject (non-empty, no control characters, up to 2048 and 512 bytes). The external identity is linked by the exact issuer/subject pair, never by email match. The local identifier must not be replaced by the subject.
- `UserResolver` belongs to the application: it resolves that link and decides provisioning. It can use its own repository and user model; the library does not know its tables.
- `AuthService<User>` goes in the state of routers with protected routes (`FromRef`; see [`guides::components`](crate::guides::components)) and reuses hydration within the request, not across requests.
- `CurrentUser<User>` requires an identity and a local user. `OptionalUser<User>` only returns `None` when credentials are actually absent: errors and unlinked identities are not downgraded to anonymous.
- A handler without a user extractor runs neither authentication nor hydration; its policy is public within the application, regardless of external gateway restrictions.

The HTTP boundary gives the use case a trusted identity and validated input; the use case remains responsible for authorization and business rules, relying on SQL constraints and atomic operations.

## Optional profile

Providers only propagate `name` and `email` from a verified JWT. `AuthProfile::from_claims` (or `AuthProfile::new`) normalizes them with trim and validates them before handing them to the resolver; it is the only way to build a profile: a name of 1–100 characters without control characters and a valid email of up to 320 characters. If either is missing, the profile is `None`; an invalid complete profile is rejected.

The profile is not part of the external key and does not contain roles or permissions. A signed email does not imply a verified email. The resolver decides whether it can create an account with that profile; it must not link by email, copy privileges or automatically overwrite an existing local profile. A concurrent sign-up must be protected with integrity and atomicity in its storage.

Deleting a local user does not revoke the remote identity; if the resolver allows provisioning, a still-valid token could recreate it. Deactivation, blocking and synchronization are application policies.

## Errors

| Case | HTTP result |
|---|---|
| No credential and `CurrentUser` | `401 unauthorized`, with `WWW-Authenticate: Bearer` |
| No credential and `OptionalUser` | No user |
| Invalid credential, even with `OptionalUser` | `401 unauthorized` |
| Valid identity without a resolved local user | `403 account_not_linked` |
| Invalid complete profile | `401 unauthorized` |
| Resolver error | `500 internal_error`, or `503 service_unavailable` if PostgreSQL is unavailable |
| The required keys cannot be refreshed | `503 authentication_unavailable` |

Do not return internal details or log tokens, cookies or credential headers. Configuration and variables are described in this package's `configuration` guide.

## JWT verifier: `jwt`, `better-auth-jwt` and `cognito`

The three providers are the same verifier ([`auth::providers::jwt::JwtProvider`](crate::auth::providers::jwt::JwtProvider)) with different configuration. They verify `Authorization: Bearer` with the public keys of a JWKS.

**A single algorithm, fixed by configuration.** The token does not choose it: if its `alg` header does not match, it is rejected before looking up keys. No alternatives are tried, and `none` and symmetric algorithms (HS*) do not exist in this verifier.

| Algorithm | Key required in the JWKS | Typical issuers |
|---|---|---|
| `EdDSA` | OKP/Ed25519, 32-byte `x` | Better Auth |
| `RS256` | RSA from 2048 to 8192 bits, odd exponent | Cognito, Auth0, Keycloak, Entra ID, Google |
| `ES256` | EC P-256, 32-byte `x` and `y` | Issuers with elliptic curve keys |

**Claims.** The signature, exact `iss`, the audience, `exp`, `nbf` when present, `sub` and `iat` (not in the future) are validated, with 30 seconds of leeway. The audience is checked in `aud` or, for issuers whose access tokens do not carry it, in `client_id` ([`Audience`](crate::auth::providers::jwt::Audience)). Expected claims (such as `token_use` in Cognito) must have exactly their value. A profile claim with a type other than string invalidates the token.

**JWKS.**
- The URL is the configured one, never `jku`, `x5u` or other token fields. HTTPS is required except for loopback/localhost, with no credentials, query or redirects.
- Only keys of the type, curve and `alg` of the configured algorithm are used, with `use` = `sig` and `key_ops` with `verify` when present. The others are ignored, because a JWKS can publish encryption keys or keys for other algorithms.
- An applicable key that is malformed or weak, or two with the same `kid`, invalidate the whole JWKS. Without any applicable key, startup fails.

**Limits and cache.** 16 KiB per token, 256 KiB per JWKS and 64 keys. When the provider is built, a usable JWKS is downloaded or startup fails. The cache lasts `AUTH_JWKS_CACHE_SECONDS` (300 by default).

- **Refresh.** With the HTTP runtime and `.auth()`, a background task renews the JWKS at 80 % of the cache lifetime, so requests do not wait for the download; if it fails, it retries every 30 seconds. In Lambda there is no task, because the environment is frozen between invocations: the first verification that finds the cache expired refreshes it. A provider built in `build_app` with `JwtProvider::new` enables the task with [`JwtProvider::spawn_key_refresh`](crate::auth::providers::jwt::JwtProvider::spawn_key_refresh).
- **Unknown `kid`.** Triggers an early refresh, with a 30-second cooldown. Refreshes are coordinated across requests, and failures and cancellations have a 30-second backoff.
- **JWKS down.** If the refresh fails, the already known keys are still used up to `AUTH_JWKS_MAX_STALE_SECONDS` (3600 by default, maximum 86400) after the cache expires, and a warning is logged. That way, a brief issuer outage does not leave users with already issued tokens without authentication. A `kid` that was not in the cache gets `503`, as do keys older than that margin. With `0`, an expired cache is never used.
- **Retired keys.** If a successful refresh no longer includes a key, tokens signed with it are rejected from that moment on, without waiting for the previous margin.

The margin is a trade-off: during that time, a key removed from the JWKS while the issuer was not responding is still accepted. If the issuer rotates keys because of a compromise, reduce it or use `0`.

Plan the publication of new keys before issuing tokens with them. JWKS does not check session revocation: a token can remain valid until it expires. Use short-lived tokens where appropriate.

`cargo audit` may flag RUSTSEC-2023-0071 in the `rsa` crate, which `jsonwebtoken` always includes. The advisory affects decrypting and signing with an RSA private key; this verifier only checks signatures with public keys.

### Better Auth (`better-auth-jwt`)

[`JwtConfig::better_auth`](crate::auth::providers::jwt::JwtConfig::better_auth): EdDSA/Ed25519, like the default Better Auth JWT plugin, and audience in `aud`. Keep the plugin's default EdDSA keys and use this preset; RSA is not needed on AWS, because the API verifies the token itself, also in Lambda. Only a Better Auth service that cannot change its algorithm (`jwks.keyPairConfig.alg: "RS256"`, for example) is verified with the generic `AUTH_PROVIDER=jwt` and that algorithm: the preset does not try alternatives. It needs no private keys or `BETTER_AUTH_SECRET`. The plugin's JWT and the session cookie are different credentials; use the JWT as Bearer. `iss`, `aud` and the JWKS path do not have to be the same URL: check the issuer's contract without disabling its validation.

The package's `examples/better_auth.rs` example includes the plugin configuration, the variables and the request with the token.

### Amazon Cognito (`cognito`)

[`JwtConfig::cognito`](crate::auth::providers::jwt::JwtConfig::cognito) derives everything from the user pool (`<region>_<id>`): issuer `https://cognito-idp.<region>.amazonaws.com/<pool>`, JWKS `<issuer>/.well-known/jwks.json` and RS256. The token type is chosen explicitly:

| `AUTH_COGNITO_TOKEN_USE` | Client checked in | `token_use` | Profile for provisioning |
|---|---|---|---|
| `access` (recommended by AWS for APIs) | `client_id` | `access` | Only if a *pre token generation* trigger adds `name` and `email` |
| `id` | `aud` | `id` | The user's `name` and `email`, if those attributes exist |

With access tokens without a profile, an already linked identity is hydrated normally, but a new one cannot be provisioned (`403`). The Cognito `sub` is stable per user and pool. Groups (`cognito:groups`) and scopes are not propagated: business authorization belongs to the application.

The package's `examples/cognito.rs` example creates a user pool, an app client and a test user with the AWS CLI, and shows how to obtain an ID or access token and the request.

### Custom configuration (`jwt` or programmatic)

`AUTH_PROVIDER=jwt` supports any compatible issuer by specifying algorithm, issuer, audience and JWKS. For settings that have no variable (`Audience::ClientId`, expected claims), build the provider in `build_app` without declaring `.auth()`:

```rust,no_run
# #[cfg(feature = "auth-jwt")]
# async fn example<R: wx_api::auth::UserResolver>(resolver: R) -> anyhow::Result<()> {
use wx_api::auth::{AuthService, providers::jwt::{Audience, JwtAlgorithm, JwtConfig, JwtProvider}};

let mut config = JwtConfig::new(
    JwtAlgorithm::Rs256,
    "https://issuer.example",
    Audience::ClientId("my-client".into()),
    "https://issuer.example/.well-known/jwks.json",
);
config.expected_claims = vec![("token_type".into(), "access".into())];
let auth = AuthService::new(JwtProvider::new(config).await?, resolver);
# let _ = auth;
# Ok(())
# }
```

`JwtProvider::new` returns [`wx_api::Error`](crate::Error): `Configuration` if the configuration is invalid (with [`ConfigError::setting`](crate::ConfigError::setting)) and `AuthenticationUnavailable` if the JWKS does not respond or has no keys for the algorithm. With `?` in `build_app`, `run` keeps that variant.

## Custom provider

An application with another credential (API keys, sessions, mTLS at the gateway…) implements [`AuthenticationProvider`](crate::auth::AuthenticationProvider) and builds the service in `build_app`, without declaring `.auth()`. That way `AUTH_PROVIDER` is not read and the provider can use application resources, such as the pool. Its configuration errors still stop startup before serving.

```rust
use wx_api::axum::http::request::Parts;
use wx_api::{
    auth::{AuthIdentity, AuthenticationProvider, bearer_token},
    http::ApiError,
};

const ISSUER: &str = "urn:example:api-keys";

struct ApiKeyProvider {
    // For example, the pool to look up keys with parameterized SQL.
}

impl ApiKeyProvider {
    async fn subject_for(&self, _key: &str) -> anyhow::Result<Option<String>> {
        Ok(None)
    }
}

impl AuthenticationProvider for ApiKeyProvider {
    async fn authenticate(&self, parts: &Parts) -> Result<Option<AuthIdentity>, ApiError> {
        // Same strict parsing as the built-in providers: no header → anonymous.
        let Some(key) = bearer_token(parts)? else {
            return Ok(None);
        };
        let subject = self
            .subject_for(key)
            .await
            .map_err(|_| ApiError::AuthenticationUnavailable)?
            .ok_or(ApiError::Unauthorized)?;
        AuthIdentity::new(ISSUER, subject, None)
            .map(Some)
            .map_err(|_| ApiError::Unauthorized)
    }
}
```

Rules for a custom provider, the same ones the built-in providers follow:
- Return `Ok(None)` only when the credential is actually absent. A credential that is present but invalid is `Unauthorized`, and a dependency failure is `AuthenticationUnavailable`.
- Build the identity with `AuthIdentity::new` and the profile with `AuthProfile::from_claims`, only with verified data.
- An issuer of its own, stable per identity source: the link is the issuer/subject pair.
- Do not log the credential or include it in errors.

## AWS HTTP API v2 and Lambda

In Lambda the API verifies the token the same way as outside it: `runtime-lambda` plus the verifier feature (`auth-better-auth-jwt`, `auth-cognito` or `auth-jwt`). API Gateway forwards the request without a JWT authorizer: a single verification path in every runtime, with the same `401`/`403` responses, without the native authorizer's restriction to RSA and compatible with MCP, whose `401` must carry a `WWW-Authenticate` header that the gateway does not generate.

Deployment obligations:

1. Do not assign a JWT authorizer to the routes: it would reject requests before the API, with a different error format.
2. Restrict `lambda:InvokeFunction` to the allowed API/account through IAM, `SourceArn` and `SourceAccount`, and do not enable direct access or public Function URLs.
3. Configure networking, PostgreSQL TLS and secrets independently of JWT. The function needs outbound access to the Internet (or to the issuer) to download the JWKS on each cold start.
4. Limit requests at the gateway (*throttling*) or with WAF: requests without a token also invoke the function.

Local tests do not validate a real deployment or its IAM permissions.
