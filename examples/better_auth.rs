//! API that accepts the JWTs of the Better Auth `jwt` plugin.
//!
//! # 1. Better Auth (TypeScript server)
//!
//! ```ts
//! import { betterAuth } from "better-auth";
//! import { jwt } from "better-auth/plugins";
//!
//! export const auth = betterAuth({
//!   baseURL: "http://localhost:3000",
//!   // Defaults: EdDSA/Ed25519, issuer and audience = baseURL, 15 minutes, `sub` = user id,
//!   // and the full user (including `name` and `email`) in the payload.
//!   plugins: [jwt()],
//! });
//! ```
//!
//! The plugin needs its `jwks` table (`npx auth migrate`). Do not change `keyPairConfig` to
//! another algorithm: `better-auth-jwt` requires EdDSA. If `definePayload` is narrowed, keep
//! `name` and `email` so that new users can be registered.
//!
//! # 2. This API
//!
//! ```sh
//! AUTH_PROVIDER=better-auth-jwt \
//! AUTH_ISSUER=http://localhost:3000 \
//! AUTH_AUDIENCE=http://localhost:3000 \
//! AUTH_JWKS_URL=http://localhost:3000/api/auth/jwks \
//! PORT=8080 \
//! cargo run -p wx-api --example better_auth --features auth-better-auth-jwt
//! ```
//!
//! `AUTH_ISSUER` and `AUTH_AUDIENCE` must match the plugin's `jwt.issuer` and `jwt.audience`
//! (by default, `baseURL`). HTTP is only accepted on loopback: in deployment all three URLs are
//! `https://`. The API downloads the JWKS at startup, so Better Auth must be running first.
//!
//! # 3. Request
//!
//! The frontend obtains the JWT with its session, through `authClient.token()` (`jwtClient`
//! plugin) or `GET /api/auth/token`, and sends it as a Bearer. The session cookie is not a
//! valid Bearer.
//!
//! ```sh
//! curl -H "Authorization: Bearer $TOKEN" http://localhost:8080/me
//! ```
//!
//! The first request registers the user with the token's `name` and `email`; later ones find
//! them by issuer + subject.

mod support;

use utoipa::OpenApi;
use wx_api::{
    Application,
    components::{Auth, Components, Resources},
};

async fn build_app(resources: Resources<(), (), Auth>) -> anyhow::Result<Application> {
    // `AUTH_PROVIDER` selects the provider: this code is the same for any issuer.
    let auth = resources
        .auth_service(support::InMemoryResolver::default())
        .await?;
    Ok(Application::new(
        support::router(auth),
        support::ExampleApi::openapi(),
    ))
}

#[tokio::main]
async fn main() -> Result<(), wx_api::Error> {
    wx_api::run(Components::new().auth(), build_app).await
}
