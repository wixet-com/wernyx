//! API que acepta los tokens de un user pool de Amazon Cognito.
//!
//! # 1. User pool (AWS CLI)
//!
//! Para pruebas: un user pool, un app client sin secreto que admita usuario y contraseña y un
//! usuario con `email` y `name`. En producción el login suele ser Hosted UI, Amplify u OAuth;
//! la API no cambia.
//!
//! ```sh
//! POOL=$(aws cognito-idp create-user-pool --pool-name wx-api-demo \
//!   --query UserPool.Id --output text)                      # p. ej. eu-west-1_AbC123
//! CLIENT=$(aws cognito-idp create-user-pool-client --user-pool-id "$POOL" --client-name api \
//!   --explicit-auth-flows ALLOW_USER_PASSWORD_AUTH ALLOW_REFRESH_TOKEN_AUTH \
//!   --query UserPoolClient.ClientId --output text)
//! aws cognito-idp admin-create-user --user-pool-id "$POOL" --username ana \
//!   --user-attributes Name=email,Value=ana@example.com Name=name,Value=Ana \
//!   --message-action SUPPRESS
//! aws cognito-idp admin-set-user-password --user-pool-id "$POOL" --username ana \
//!   --password 'Contraseña-de-prueba-1' --permanent
//! ```
//!
//! # 2. Esta API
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
//! El issuer (`https://cognito-idp.<región>.amazonaws.com/<pool>`), el JWKS y RS256 salen del
//! user pool. En Lambda se compila con `--features runtime-lambda,auth-cognito` y no hace
//! falta el authorizer de API Gateway.
//!
//! # 3. Petición
//!
//! ```sh
//! TOKEN=$(aws cognito-idp initiate-auth --client-id "$CLIENT" --auth-flow USER_PASSWORD_AUTH \
//!   --auth-parameters USERNAME=ana,PASSWORD='Contraseña-de-prueba-1' \
//!   --query AuthenticationResult.IdToken --output text)
//! curl -H "Authorization: Bearer $TOKEN" http://localhost:8080/me
//! ```
//!
//! # ID token o access token
//!
//! `AUTH_COGNITO_TOKEN_USE` decide qué token acepta la API, y solo ese: un access token con
//! `id` (o al revés) da `401`.
//!
//! - `id`: el cliente se comprueba en `aud`. Lleva `name` y `email`, así que la primera
//!   petición da de alta al usuario.
//! - `access` (lo que AWS recomienda para APIs; enviar `AuthenticationResult.AccessToken`): el
//!   cliente se comprueba en `client_id`. No lleva `name` ni `email` salvo que un trigger
//!   *pre token generation* V2 (plan Essentials o Plus) los añada. Sin ellos, los usuarios ya
//!   vinculados funcionan, pero uno nuevo recibe `403` porque no puede darse de alta.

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
