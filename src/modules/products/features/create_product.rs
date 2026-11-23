use serde::Deserialize;
use utoipa::ToSchema;
use validator::Validate;
use wx_api::axum::{Json, extract::State, http::StatusCode};

use super::super::{
    application::UseCases,
    domain::{
        model::{NewProduct, Product},
        repository::ProductRepository,
    },
};
use crate::modules::users::domain::model::AppUser;
use wx_api::{
    auth::CurrentUser,
    http::{ApiError, ApiErrorResponse, ValidatedJson},
    input::trim,
};

#[derive(Debug, Deserialize, ToSchema, Validate)]
#[serde(deny_unknown_fields)]
pub struct ProductCreateRequest {
    #[serde(deserialize_with = "trim")]
    #[validate(length(min = 1, max = 100), non_control_character)]
    #[schema(min_length = 1, max_length = 100, example = "Teclado")]
    pub name: String,
    #[serde(deserialize_with = "trim")]
    #[validate(length(min = 1, max = 2000), non_control_character)]
    #[schema(min_length = 1, max_length = 2000)]
    pub description: String,
}

impl From<ProductCreateRequest> for NewProduct {
    fn from(request: ProductCreateRequest) -> Self {
        Self {
            name: request.name,
            description: request.description,
        }
    }
}

#[utoipa::path(
    post,
    path = "/products",
    request_body = ProductCreateRequest,
    responses(
        (status = 201, description = "Producto creado", body = Product),
        (status = 400, description = "JSON mal formado", body = ApiErrorResponse),
        (status = 401, description = "Se requiere autenticación", body = ApiErrorResponse),
        (status = 403, description = "Identidad sin usuario local", body = ApiErrorResponse),
        (status = 413, description = "Cuerpo demasiado grande", body = ApiErrorResponse),
        (status = 415, description = "Se requiere JSON", body = ApiErrorResponse),
        (status = 422, description = "Entrada inválida", body = ApiErrorResponse),
        (status = 500, description = "Error interno", body = ApiErrorResponse),
        (status = 503, description = "Autenticación no disponible", body = ApiErrorResponse)
    ),
    security(("bearerAuth" = [])),
    tag = "Products"
)]
pub async fn handler<R: ProductRepository>(
    State(use_cases): State<UseCases<R>>,
    CurrentUser(user): CurrentUser<AppUser>,
    ValidatedJson(request): ValidatedJson<ProductCreateRequest>,
) -> Result<(StatusCode, Json<Product>), ApiError> {
    let product = use_cases
        .create_product(user.id, NewProduct::from(request))
        .await?;
    Ok((StatusCode::CREATED, Json(product)))
}
