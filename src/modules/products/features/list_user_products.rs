use wx_api::axum::{
    Json,
    extract::{Path, State},
};

use super::super::{
    application::UseCases,
    domain::{model::Product, repository::ProductRepository},
};
use super::list_products::ListProductsRequest;
use crate::modules::users::domain::model::AppUser;
use wx_api::{
    auth::CurrentUser,
    http::{ApiError, ApiErrorResponse, ValidatedQuery},
    input::IdRequest,
    pagination::CursorPage,
};

#[utoipa::path(
    get,
    path = "/users/{id}/products",
    params(IdRequest, ListProductsRequest),
    responses(
        (status = 200, description = "Página de productos del usuario autenticado indicado en la ruta", body = CursorPage<Product>),
        (status = 400, description = "ID, parámetros o cursor inválidos", body = ApiErrorResponse),
        (status = 401, description = "Se requiere autenticación", body = ApiErrorResponse),
        (status = 403, description = "Identidad sin usuario local", body = ApiErrorResponse),
        (status = 404, description = "El usuario de la ruta no corresponde al usuario autenticado", body = ApiErrorResponse),
        (status = 422, description = "Parámetros inválidos", body = ApiErrorResponse),
        (status = 500, description = "Error interno", body = ApiErrorResponse),
        (status = 503, description = "Autenticación no disponible", body = ApiErrorResponse)
    ),
    security(("bearerAuth" = [])),
    tag = "Products"
)]
pub async fn handler<R: ProductRepository>(
    State(use_cases): State<UseCases<R>>,
    CurrentUser(user): CurrentUser<AppUser>,
    Path(parent): Path<IdRequest>,
    query: ValidatedQuery<ListProductsRequest>,
) -> Result<Json<CursorPage<Product>>, ApiError> {
    Ok(Json(
        use_cases
            .list_user_products(user.id, parent.id, query.0.into_input())
            .await?,
    ))
}
