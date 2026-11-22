use axum::{Router, routing::get};
use utoipa::OpenApi;

use super::{application::UseCases, domain::repository::ProductRepository, features};
use wx_api::http::BearerAuth;
use wx_api::pagination::CursorSigner;

#[derive(OpenApi)]
#[openapi(
    paths(
        features::list_products::handler,
        features::create_product::handler,
        features::delete_product::handler,
        features::list_user_products::handler,
    ),
    modifiers(&BearerAuth)
)]
struct ProductsApi;

pub fn router<R: ProductRepository>(
    repository: R,
    signer: CursorSigner,
) -> (Router, utoipa::openapi::OpenApi) {
    let router = Router::new()
        .route(
            "/products",
            get(features::list_products::handler::<R>).post(features::create_product::handler::<R>),
        )
        .route(
            "/products/{id}",
            axum::routing::delete(features::delete_product::handler::<R>),
        )
        .nest(
            "/users/{id}",
            Router::new().route("/products", get(features::list_user_products::handler::<R>)),
        )
        .with_state(UseCases::new(repository, signer));
    (router, ProductsApi::openapi())
}
