mod auth;
pub mod database;
#[cfg(not(feature = "runtime-lambda"))]
pub mod server;

use crate::modules::products::infrastructure::PostgresProductRepository;
use crate::modules::users::infrastructure::PostgresUserRepository;
use crate::modules::{products, users};
use crate::shared::pagination::CursorSigner;

pub async fn build_app(database_url: &str) -> anyhow::Result<axum::Router> {
    // Fallar antes de conectar si falta la clave; nunca usar una clave por defecto.
    let encoded_key = std::env::var("CURSOR_HMAC_KEY").map_err(|_| {
        anyhow::anyhow!(
            "Falta CURSOR_HMAC_KEY válido: debe contener 32 bytes aleatorios codificados en Base64"
        )
    })?;
    let signer = CursorSigner::from_base64(&encoded_key)?;
    let pool = database::create_pool(database_url)?;
    let repository = PostgresUserRepository::new(pool.clone());
    let auth = auth::from_env(repository.clone()).await?;
    database::check_connection(&pool).await?;
    let (user_router, mut openapi) = users::router::router(repository, signer.clone());
    let (product_router, product_api) =
        products::router::router(PostgresProductRepository::new(pool), signer);
    openapi.merge(product_api);
    let router = user_router.merge(product_router);

    Ok(router
        .route(
            "/openapi.json",
            axum::routing::get(move || async move { axum::Json(openapi) }),
        )
        .layer(axum::Extension(auth)))
}
