//! API that accepts the tokens of an Amazon Cognito user pool.
//!
//! # 1. User pool (AWS CLI)
//!
//! For testing: a user pool, an app client without a secret that allows username and password,
//! and a user with `email` and `name`. In production the login is usually Hosted UI, Amplify or
//! OAuth; the API does not change.
//!
//! ```sh
//! POOL=$(aws cognito-idp create-user-pool --pool-name wx-api-demo \
//!   --query UserPool.Id --output text)                      # e.g. eu-west-1_AbC123
//! CLIENT=$(aws cognito-idp create-user-pool-client --user-pool-id "$POOL" --client-name api \
//!   --explicit-auth-flows ALLOW_USER_PASSWORD_AUTH ALLOW_REFRESH_TOKEN_AUTH \
//!   --query UserPoolClient.ClientId --output text)
//! aws cognito-idp admin-create-user --user-pool-id "$POOL" --username ana \
//!   --user-attributes Name=email,Value=ana@example.com Name=name,Value=Ana \
//!   --message-action SUPPRESS
//! aws cognito-idp admin-set-user-password --user-pool-id "$POOL" --username ana \
//!   --password 'Test-password-1' --permanent
//! ```
//!
//! # 2. This API
//!
//! ```sh
//! AUTH_PROVIDER=cognito \
//! AUTH_COGNITO_USER_POOL_ID="$POOL" \
//! AUTH_COGNITO_CLIENT_ID="$CLIENT" \
//! AUTH_COGNITO_TOKEN_USE=id \
//! PORT=8080 \
//! cargo run -p wx-api --example cognito --features auth-cognito
//! ```
//!
//! The issuer (`https://cognito-idp.<region>.amazonaws.com/<pool>`), the JWKS and RS256 come
//! from the user pool. On Lambda it is built with `--features runtime-lambda,auth-cognito` and
//! no API Gateway authorizer is needed.
//!
//! # 3. Request
//!
//! ```sh
//! TOKEN=$(aws cognito-idp initiate-auth --client-id "$CLIENT" --auth-flow USER_PASSWORD_AUTH \
//!   --auth-parameters USERNAME=ana,PASSWORD='Test-password-1' \
//!   --query AuthenticationResult.IdToken --output text)
//! curl -H "Authorization: Bearer $TOKEN" http://localhost:8080/me
//! ```
//!
//! # ID token or access token
//!
//! `AUTH_COGNITO_TOKEN_USE` decides which token the API accepts, and only that one: an access
//! token with `id` (or the other way round) gives `401`.
//!
//! - `id`: the client is checked in `aud`. It carries `name` and `email`, so the first request
//!   registers the user.
//! - `access` (what AWS recommends for APIs; send `AuthenticationResult.AccessToken`): the
//!   client is checked in `client_id`. It carries no `name` or `email` unless a *pre token
//!   generation* V2 trigger (Essentials or Plus plan) adds them. Without them, already linked
//!   users work, but a new one gets `403` because it cannot be registered.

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
