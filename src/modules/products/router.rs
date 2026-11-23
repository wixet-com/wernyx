use utoipa::OpenApi;
use wx_api::axum::{Router, extract::FromRef, routing::get};

use super::{application::UseCases, domain::repository::ProductRepository, features};
use crate::modules::users::domain::model::AppUser;
use wx_api::auth::AuthService;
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

/// Estado de las rutas: casos de uso y autenticación (para `CurrentUser<AppUser>`).
#[derive(Clone)]
pub struct ProductsState<R> {
    use_cases: UseCases<R>,
    auth: AuthService<AppUser>,
}

impl<R: Clone> FromRef<ProductsState<R>> for UseCases<R> {
    fn from_ref(state: &ProductsState<R>) -> Self {
        state.use_cases.clone()
    }
}

impl<R> FromRef<ProductsState<R>> for AuthService<AppUser> {
    fn from_ref(state: &ProductsState<R>) -> Self {
        state.auth.clone()
    }
}

pub fn router<R: ProductRepository>(
    repository: R,
    signer: CursorSigner,
    auth: AuthService<AppUser>,
) -> (Router, utoipa::openapi::OpenApi) {
    let router = Router::new()
        .route(
            "/products",
            get(features::list_products::handler::<R>).post(features::create_product::handler::<R>),
        )
        .route(
            "/products/{id}",
            wx_api::axum::routing::delete(features::delete_product::handler::<R>),
        )
        .nest(
            "/users/{id}",
            Router::new().route("/products", get(features::list_user_products::handler::<R>)),
        )
        .with_state(ProductsState {
            use_cases: UseCases::new(repository, signer),
            auth,
        });
    (router, ProductsApi::openapi())
}
