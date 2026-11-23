use wx_api::axum::{
    Json,
    extract::{Path, State},
};

use super::super::{
    application::UseCases,
    domain::{model::User, repository::UserRepository},
};
use wx_api::http::{ApiError, ApiErrorResponse};
use wx_api::input::IdRequest;

#[utoipa::path(
    get,
    path = "/users/{id}",
    params(IdRequest),
    responses(
        (status = 200, description = "Usuario encontrado", body = User),
        (status = 400, description = "ID con formato UUID inválido"),
        (status = 404, description = "Usuario no encontrado", body = ApiErrorResponse),
        (status = 500, description = "Error de persistencia", body = ApiErrorResponse)
    ),
    tag = "Users"
)]
pub async fn handler<R: UserRepository>(
    State(use_cases): State<UseCases<R>>,
    Path(request): Path<IdRequest>,
) -> Result<Json<User>, ApiError> {
    Ok(Json(use_cases.get_user(request.id).await?))
}
