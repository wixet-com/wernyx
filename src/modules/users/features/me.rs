use wx_api::axum::Json;
use wx_api::axum::extract::State;

use super::super::{
    application::UseCases,
    domain::{model::AppUser, repository::UserRepository},
};
use wx_api::{
    auth::CurrentUser,
    http::{ApiError, ApiErrorResponse},
};

#[utoipa::path(
    get,
    path = "/me",
    security(("bearerAuth" = [])),
    responses(
        (status = 200, description = "Usuario local autenticado", body = AppUser),
        (status = 401, description = "No hay identidad autenticada válida", body = ApiErrorResponse),
        (status = 403, description = "La identidad no tiene usuario local vinculado", body = ApiErrorResponse),
        (status = 500, description = "Error de hidratación", body = ApiErrorResponse),
        (status = 503, description = "Proveedor de autenticación no disponible", body = ApiErrorResponse)
    ),
    tag = "Users"
)]
pub async fn handler<R: UserRepository>(
    State(use_cases): State<UseCases<R>>,
    CurrentUser(user): CurrentUser<AppUser>,
) -> Result<Json<AppUser>, ApiError> {
    Ok(Json(use_cases.me((*user).clone())))
}
