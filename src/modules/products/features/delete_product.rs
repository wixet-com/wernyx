use wx_api::axum::{
    extract::{Path, State},
    http::StatusCode,
};

use super::super::{application::UseCases, domain::repository::ProductRepository};
use crate::modules::users::domain::model::AppUser;
use wx_api::{
    auth::CurrentUser,
    http::{ApiError, ApiErrorResponse},
    input::IdRequest,
};

#[utoipa::path(
    delete,
    path = "/products/{id}",
    params(IdRequest),
    responses(
        (status = 204, description = "Producto eliminado"),
        (status = 400, description = "ID UUID inválido", body = ApiErrorResponse),
        (status = 401, description = "Se requiere autenticación", body = ApiErrorResponse),
        (status = 403, description = "Identidad sin usuario local", body = ApiErrorResponse),
        (status = 404, description = "Producto no encontrado", body = ApiErrorResponse),
        (status = 500, description = "Error interno", body = ApiErrorResponse),
        (status = 503, description = "Autenticación no disponible", body = ApiErrorResponse)
    ),
    security(("bearerAuth" = [])),
    tag = "Products"
)]
pub async fn handler<R: ProductRepository>(
    State(use_cases): State<UseCases<R>>,
    CurrentUser(user): CurrentUser<AppUser>,
    Path(request): Path<IdRequest>,
) -> Result<StatusCode, ApiError> {
    use_cases.delete_product(user.id, request.id).await?;
    Ok(StatusCode::NO_CONTENT)
}
