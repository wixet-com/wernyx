use wx_api::axum::{
    extract::{Path, State},
    http::StatusCode,
};

use super::super::{application::UseCases, domain::repository::UserRepository};
use wx_api::http::{ApiError, ApiErrorResponse};
use wx_api::input::IdRequest;

#[utoipa::path(
    delete,
    path = "/users/{id}",
    params(IdRequest),
    responses(
        (status = 204, description = "Usuario eliminado"),
        (status = 400, description = "ID con formato UUID inválido"),
        (status = 404, description = "Usuario no encontrado", body = ApiErrorResponse),
        (status = 409, description = "`user_has_products`: el usuario tiene productos", body = ApiErrorResponse),
        (status = 500, description = "Error de persistencia", body = ApiErrorResponse)
    ),
    tag = "Users"
)]
pub async fn handler<R: UserRepository>(
    State(use_cases): State<UseCases<R>>,
    Path(request): Path<IdRequest>,
) -> Result<StatusCode, ApiError> {
    use_cases.delete_user(request.id).await?;
    Ok(StatusCode::NO_CONTENT)
}
