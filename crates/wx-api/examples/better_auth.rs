//! API que acepta los JWT del plugin `jwt` de Better Auth.
//!
//! # 1. Better Auth (servidor TypeScript)
//!
//! ```ts
//! import { betterAuth } from "better-auth";
//! import { jwt } from "better-auth/plugins";
//!
//! export const auth = betterAuth({
//!   baseURL: "http://localhost:3000",
//!   // Por defecto: EdDSA/Ed25519, issuer y audience = baseURL, 15 minutos, `sub` = id del
//!   // usuario y el usuario completo (incluidos `name` y `email`) en el payload.
//!   plugins: [jwt()],
//! });
//! ```
//!
//! El plugin necesita su tabla `jwks` (`npx auth migrate`). No cambiar `keyPairConfig` a otro
//! algoritmo: `better-auth-jwt` exige EdDSA. Si se acota `definePayload`, mantener `name` y
//! `email` para que los usuarios nuevos puedan darse de alta.
//!
//! # 2. Esta API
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
//! `AUTH_ISSUER` y `AUTH_AUDIENCE` deben coincidir con `jwt.issuer` y `jwt.audience` del
//! plugin (por defecto, `baseURL`). HTTP solo se admite en loopback: en despliegue las tres
//! URLs son `https://`. La API descarga el JWKS al arrancar, así que Better Auth debe estar
//! levantado antes.
//!
//! # 3. Petición
//!
//! El frontend obtiene el JWT con su sesión, mediante `authClient.token()` (plugin
//! `jwtClient`) o `GET /api/auth/token`, y lo envía como Bearer. La cookie de sesión no es un
//! Bearer válido.
//!
//! ```sh
//! curl -H "Authorization: Bearer $TOKEN" http://localhost:8080/me
//! ```
//!
//! La primera petición da de alta al usuario con el `name` y `email` del token; las
//! siguientes lo encuentran por issuer + subject.

mod support;

use utoipa::OpenApi;
use wx_api::{
    Application,
    components::{Auth, Components, Resources},
};

async fn build_app(resources: Resources<(), (), Auth>) -> anyhow::Result<Application> {
    // El provider lo elige `AUTH_PROVIDER`: este código es igual para cualquier emisor.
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
