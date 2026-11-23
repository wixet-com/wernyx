use serde::Deserialize;
use utoipa::IntoParams;
use validator::Validate;
use wx_api::axum::{Json, extract::State};

use super::super::{
    application::{ListUsersInput, UseCases},
    domain::{
        model::UserRecord,
        repository::{UserFilters, UserRepository, UserSort},
    },
};
use wx_api::{
    http::{ApiError, ApiErrorResponse, ValidatedQuery},
    input::trim_optional,
    pagination::{CursorPage, SortDirection, default_page_limit},
};

#[derive(Debug, Deserialize, IntoParams, Validate)]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields)]
pub struct ListUsersRequest {
    #[serde(default = "default_page_limit")]
    #[validate(range(min = 1, max = 100))]
    #[param(minimum = 1, maximum = 100, default = 20)]
    pub limit: u16,
    /// Cursor opaco devuelto por la página anterior. No modificar.
    #[validate(length(min = 1, max = 4096))]
    #[param(min_length = 1, max_length = 4096)]
    pub after: Option<String>,
    #[serde(default)]
    #[param(inline, default = "id")]
    pub sort: UserSort,
    #[serde(default)]
    #[param(inline, default = "desc")]
    pub direction: SortDirection,
    /// Contenido literal, sin distinguir mayúsculas; vacío equivale a no filtrar. Al menos 3
    /// caracteres: el índice de trigramas no ayuda con menos.
    #[serde(default, deserialize_with = "trim_optional")]
    #[validate(length(min = 3, max = 100))]
    #[param(min_length = 3, max_length = 100)]
    pub first_name: Option<String>,
    /// Se combina con first_name mediante AND. % y _ son caracteres literales. Al menos 3
    /// caracteres.
    #[serde(default, deserialize_with = "trim_optional")]
    #[validate(length(min = 3, max = 100))]
    #[param(min_length = 3, max_length = 100)]
    pub last_name: Option<String>,
}

impl ListUsersRequest {
    fn into_input(self) -> ListUsersInput {
        ListUsersInput {
            limit: self.limit,
            sort: self.sort,
            direction: self.direction,
            filters: UserFilters {
                first_name: self.first_name,
                last_name: self.last_name,
            },
            after: self.after,
        }
    }
}

#[utoipa::path(
    get,
    path = "/users",
    params(ListUsersRequest),
    responses(
        (status = 200, description = "Página de usuarios. No es una instantánea entre peticiones.", body = CursorPage<UserRecord>),
        (status = 400, description = "Parámetros o cursor inválidos", body = ApiErrorResponse),
        (status = 422, description = "Restricciones de parámetros incumplidas", body = ApiErrorResponse),
        (status = 500, description = "Error de persistencia", body = ApiErrorResponse)
    ),
    tag = "Users"
)]
pub async fn handler<R: UserRepository>(
    State(use_cases): State<UseCases<R>>,
    ValidatedQuery(request): ValidatedQuery<ListUsersRequest>,
) -> Result<Json<CursorPage<UserRecord>>, ApiError> {
    Ok(Json(use_cases.list_users(request.into_input()).await?))
}
