use wx_api::axum::{extract::State, http::StatusCode};

use super::super::{
    application::UseCases,
    domain::{model::AppUser, repository::UserRepository},
};
use wx_api::{
    auth::CurrentUser,
    http::{ApiError, ApiErrorResponse},
};

#[utoipa::path(
    delete,
    path = "/me",
    security(("bearerAuth" = [])),
    responses(
        (status = 204, description = "Cuenta y productos propios eliminados"),
        (status = 401, description = "No hay identidad autenticada válida", body = ApiErrorResponse),
        (status = 403, description = "La identidad no tiene usuario local vinculado", body = ApiErrorResponse),
        (status = 404, description = "La cuenta ya se había eliminado", body = ApiErrorResponse),
        (status = 500, description = "Error de persistencia", body = ApiErrorResponse),
        (status = 503, description = "Proveedor de autenticación no disponible", body = ApiErrorResponse)
    ),
    tag = "Users"
)]
pub async fn handler<R: UserRepository>(
    State(use_cases): State<UseCases<R>>,
    CurrentUser(user): CurrentUser<AppUser>,
) -> Result<StatusCode, ApiError> {
    use_cases.delete_account(user.id).await?;
    Ok(StatusCode::NO_CONTENT)
}
