//! Common HTTP conventions, with no business logic.

use std::collections::BTreeMap;

use axum::{
    Json,
    extract::{
        FromRequest, FromRequestParts, Query, Request,
        rejection::{JsonRejection, QueryRejection},
    },
    http::StatusCode,
    response::{IntoResponse, Response},
};
use axum_valid::{Valid, ValidationRejection};
use serde::{Serialize, de::DeserializeOwned};
use utoipa::ToSchema;
use validator::{Validate, ValidationErrors, ValidationErrorsKind};

/// Shared security scheme for each module's OpenAPI documents.
pub struct BearerAuth;

impl utoipa::Modify for BearerAuth {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
        openapi
            .components
            .get_or_insert_with(Default::default)
            .add_security_scheme(
                "bearerAuth",
                SecurityScheme::Http(
                    HttpBuilder::new()
                        .scheme(HttpAuthScheme::Bearer)
                        .bearer_format("JWT")
                        .build(),
                ),
            );
    }
}

#[derive(Debug, Serialize, ToSchema)]
#[non_exhaustive]
pub struct ValidationIssue {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Serialize, ToSchema)]
#[non_exhaustive]
pub struct ApiErrorResponse {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub errors: Option<BTreeMap<String, Vec<ValidationIssue>>>,
}

#[derive(Debug)]
#[non_exhaustive]
pub enum ApiError {
    NotFound,
    Unauthorized,
    Forbidden,
    AuthenticationUnavailable,
    /// The request exceeded `REQUEST_TIMEOUT_SECONDS`; emitted by the common layer, not handlers.
    RequestTimeout,
    Internal(anyhow::Error),
    Validation(ValidationErrors),
    InvalidJson(JsonRejection),
    BadRequest {
        code: &'static str,
        message: &'static str,
    },
    /// `409` with a stable `code` per case; see [`crate::application::ApplicationError::Conflict`].
    Conflict {
        code: &'static str,
        message: &'static str,
    },
    InvalidQuery(QueryRejection),
}

impl From<anyhow::Error> for ApiError {
    fn from(error: anyhow::Error) -> Self {
        Self::Internal(error)
    }
}

impl From<crate::application::ApplicationError> for ApiError {
    fn from(error: crate::application::ApplicationError) -> Self {
        match error {
            crate::application::ApplicationError::NotFound => Self::NotFound,
            crate::application::ApplicationError::Forbidden => Self::Forbidden,
            crate::application::ApplicationError::Conflict { code, message } => {
                Self::Conflict { code, message }
            }
            crate::application::ApplicationError::InvalidCursor => Self::BadRequest {
                code: "invalid_cursor",
                message: "Invalid cursor",
            },
            crate::application::ApplicationError::Internal(error) => Self::Internal(error),
        }
    }
}

impl ApiError {
    /// Public status and body. Log internal errors here, without exposing their detail:
    /// HTTP responses and MCP tool errors share it.
    pub(crate) fn into_parts(self) -> (StatusCode, ApiErrorResponse) {
        let (status, code, message, errors) = match self {
            Self::NotFound => (
                StatusCode::NOT_FOUND,
                "not_found",
                "Resource not found",
                None,
            ),
            Self::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Authentication required",
                None,
            ),
            Self::Forbidden => (
                StatusCode::FORBIDDEN,
                "forbidden",
                "The authenticated user does not have access to this resource",
                None,
            ),
            Self::AuthenticationUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "authentication_unavailable",
                "Authentication service unavailable",
                None,
            ),
            Self::RequestTimeout => (
                StatusCode::SERVICE_UNAVAILABLE,
                "request_timeout",
                "The operation exceeded the maximum allowed time",
                None,
            ),
            Self::Internal(error) if crate::database::is_unavailable(&error) => {
                // Temporary infrastructure condition, not a failure of the operation: the
                // client may retry. Logged as a warning, without a backtrace.
                tracing::warn!(
                    error = crate::error::describe(&error),
                    "PostgreSQL unavailable"
                );
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    "service_unavailable",
                    "Service temporarily unavailable",
                    None,
                )
            }
            Self::Internal(error) => {
                log_internal_error(&error);
                return (StatusCode::INTERNAL_SERVER_ERROR, internal_error_body());
            }
            Self::Validation(errors) => {
                let mut fields = BTreeMap::new();
                collect_validation_errors(&errors, "", &mut fields);
                (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "validation_error",
                    "Invalid input data",
                    Some(fields),
                )
            }
            Self::InvalidJson(rejection) => {
                let status = rejection.status();
                let (code, message) = match status {
                    StatusCode::UNSUPPORTED_MEDIA_TYPE => (
                        "unsupported_media_type",
                        "Content-Type: application/json is required",
                    ),
                    StatusCode::UNPROCESSABLE_ENTITY => (
                        "invalid_request",
                        "Required fields are missing or have invalid types",
                    ),
                    StatusCode::PAYLOAD_TOO_LARGE => {
                        ("payload_too_large", "Request body exceeds the allowed size")
                    }
                    _ => ("invalid_json", "Unable to read the JSON body"),
                };
                (status, code, message, None)
            }
            Self::BadRequest { code, message } => (StatusCode::BAD_REQUEST, code, message, None),
            Self::Conflict { code, message } => (StatusCode::CONFLICT, code, message, None),
            Self::InvalidQuery(rejection) => (
                rejection.status(),
                "invalid_query",
                "Invalid query parameters",
                None,
            ),
        };
        (
            status,
            ApiErrorResponse {
                code: code.into(),
                message: message.into(),
                errors,
            },
        )
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, body) = self.into_parts();
        let mut response = (status, Json(body)).into_response();
        if matches!(status, StatusCode::UNAUTHORIZED) {
            response.headers_mut().insert(
                axum::http::header::WWW_AUTHENTICATE,
                axum::http::HeaderValue::from_static("Bearer"),
            );
        }
        response
    }
}

/// Logs a technical error without row data (see [`crate::error::describe`]) and, if it was
/// captured (`RUST_LIB_BACKTRACE=1` or `RUST_BACKTRACE=1`), where the `anyhow::Error` was
/// created: normally the adapter's `?` that converted the PostgreSQL error.
fn log_internal_error(error: &anyhow::Error) {
    let backtrace = error.backtrace();
    if backtrace.status() == std::backtrace::BacktraceStatus::Captured {
        tracing::error!(
            error = crate::error::describe(error),
            backtrace = %backtrace,
            "Internal error"
        );
    } else {
        tracing::error!(error = crate::error::describe(error), "Internal error");
    }
}

/// Generic `500` response, without internal details. It logs nothing: the caller already did.
pub(crate) fn internal_error_response() -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(internal_error_body()),
    )
        .into_response()
}

fn internal_error_body() -> ApiErrorResponse {
    ApiErrorResponse {
        code: "internal_error".into(),
        message: "Unable to complete the operation".into(),
        errors: None,
    }
}

fn collect_validation_errors(
    errors: &ValidationErrors,
    prefix: &str,
    fields: &mut BTreeMap<String, Vec<ValidationIssue>>,
) {
    for (field, kind) in errors.errors() {
        let path = if prefix.is_empty() {
            field.to_string()
        } else {
            format!("{prefix}.{field}")
        };
        match kind {
            ValidationErrorsKind::Field(issues) => {
                fields.insert(
                    path,
                    issues
                        .iter()
                        .map(|issue| ValidationIssue {
                            code: issue.code.to_string(),
                            message: issue
                                .message
                                .as_deref()
                                .unwrap_or(match issue.code.as_ref() {
                                    "length" => "Invalid length",
                                    "range" => "Value out of allowed range",
                                    "email" => "Invalid email address",
                                    "url" => "Invalid URL",
                                    _ => "Invalid value",
                                })
                                .to_owned(),
                        })
                        .collect(),
                );
            }
            ValidationErrorsKind::Struct(nested) => {
                collect_validation_errors(nested, &path, fields)
            }
            ValidationErrorsKind::List(items) => {
                for (index, nested) in items {
                    collect_validation_errors(nested, &format!("{path}[{index}]"), fields);
                }
            }
        }
    }
}

/// Delegates extraction and validation to axum-valid; it only adapts the HTTP errors.
pub struct ValidatedJson<T>(pub T);

impl<S, T> FromRequest<S> for ValidatedJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned + Validate,
{
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Valid::<Json<T>>::from_request(request, state).await {
            Ok(Valid(Json(value))) => Ok(Self(value)),
            Err(ValidationRejection::Valid(errors)) => Err(ApiError::Validation(errors)),
            Err(ValidationRejection::Inner(rejection)) => Err(ApiError::InvalidJson(rejection)),
        }
    }
}

/// Delegates query param extraction and validation to axum-valid.
pub struct ValidatedQuery<T>(pub T);

impl<S, T> FromRequestParts<S> for ValidatedQuery<T>
where
    S: Send + Sync,
    T: DeserializeOwned + Validate,
{
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        match Valid::<Query<T>>::from_request_parts(parts, state).await {
            Ok(Valid(Query(value))) => Ok(Self(value)),
            Err(ValidationRejection::Valid(errors)) => Err(ApiError::Validation(errors)),
            Err(ValidationRejection::Inner(rejection)) => Err(ApiError::InvalidQuery(rejection)),
        }
    }
}

pub fn found<T>(value: Option<T>) -> Result<Json<T>, ApiError> {
    value.map(Json).ok_or(ApiError::NotFound)
}

pub fn deleted(was_deleted: bool) -> Result<StatusCode, ApiError> {
    if was_deleted {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NotFound)
    }
}

#[cfg(test)]
mod tests {
    use axum::{
        Router,
        body::{Body, to_bytes},
        routing::{get, post},
    };
    use serde::Deserialize;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use super::*;

    #[derive(Deserialize, Validate)]
    struct Child {
        #[validate(length(min = 1, max = 3, message = "Must be between 1 and 3 characters"))]
        name: String,
    }

    #[derive(Deserialize, Validate)]
    struct NestedRequest {
        #[validate(nested)]
        child: Child,
        #[validate(nested)]
        children: Vec<Child>,
    }

    #[tokio::test]
    async fn unavailable_database_is_a_retryable_503_and_other_internal_errors_a_500() {
        async fn body(response: Response) -> Value {
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap()
        }
        let unavailable = anyhow::Error::from(deadpool_postgres::PoolError::Timeout(
            deadpool_postgres::TimeoutType::Wait,
        ));
        let response = ApiError::from(crate::application::ApplicationError::Internal(unavailable))
            .into_response();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body(response).await["code"], "service_unavailable");

        let response = ApiError::Internal(anyhow::anyhow!("failure")).into_response();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(body(response).await["code"], "internal_error");
    }

    #[tokio::test]
    async fn validated_json_supports_other_dtos_and_nested_validation() {
        let app = Router::new().route(
            "/test",
            post(|ValidatedJson(_): ValidatedJson<NestedRequest>| async { StatusCode::CREATED }),
        );
        let request = Request::builder()
            .method("POST")
            .uri("/test")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({"child": {"name": "sensitive-value"}, "children": [{"name": ""}]})
                    .to_string(),
            ))
            .unwrap();
        let response = app.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["code"], "validation_error");
        for path in ["child.name", "children[0].name"] {
            assert_eq!(body["errors"][path][0]["code"], "length");
            assert_eq!(
                body["errors"][path][0]["message"],
                "Must be between 1 and 3 characters"
            );
        }
        assert!(!body.to_string().contains("sensitive-value"));
        assert!(!body.to_string().contains("params"));
    }

    #[tokio::test]
    async fn json_rejections_use_the_common_error_envelope() {
        let app = Router::new().route(
            "/test",
            post(|ValidatedJson(_): ValidatedJson<Child>| async { StatusCode::CREATED }),
        );
        for (content_type, data, expected_status, expected_code) in [
            (
                "application/json",
                "{",
                StatusCode::BAD_REQUEST,
                "invalid_json",
            ),
            (
                "application/json",
                "{}",
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_request",
            ),
            (
                "application/json",
                "{\"name\":42}",
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_request",
            ),
            (
                "text/plain",
                "{}",
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "unsupported_media_type",
            ),
        ] {
            let request = Request::builder()
                .method("POST")
                .uri("/test")
                .header("content-type", content_type)
                .body(Body::from(data))
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), expected_status);
            let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["code"], expected_code);
            assert!(body["message"].is_string());
        }
    }

    #[tokio::test]
    async fn application_errors_map_to_status_and_stable_codes() {
        use crate::application::ApplicationError;

        for (error, status, code) in [
            (
                ApplicationError::NotFound,
                StatusCode::NOT_FOUND,
                "not_found",
            ),
            (
                ApplicationError::Forbidden,
                StatusCode::FORBIDDEN,
                "forbidden",
            ),
            (
                ApplicationError::Conflict {
                    code: "user_in_use",
                    message: "The user has products",
                },
                StatusCode::CONFLICT,
                "user_in_use",
            ),
        ] {
            let response = ApiError::from(error).into_response();
            assert_eq!(response.status(), status);
            let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["code"], code);
            assert!(body["message"].is_string());
            assert!(body.get("errors").is_none());
        }
    }

    #[derive(Deserialize, Validate)]
    struct ListQuery {
        #[validate(range(min = 1, max = 100))]
        limit: u32,
    }

    #[tokio::test]
    async fn validated_query_accepts_valid_bounds() {
        let app = Router::new().route(
            "/test",
            get(
                |ValidatedQuery(query): ValidatedQuery<ListQuery>| async move {
                    query.limit.to_string()
                },
            ),
        );
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/test?limit=100")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(to_bytes(response.into_body(), 64).await.unwrap(), "100");
    }

    #[tokio::test]
    async fn validated_query_maps_parse_and_validation_errors_to_common_envelope() {
        let app = Router::new().route(
            "/test",
            get(|ValidatedQuery(_): ValidatedQuery<ListQuery>| async { StatusCode::OK }),
        );
        for (uri, expected_status, expected_code) in [
            ("/test?limit=nope", StatusCode::BAD_REQUEST, "invalid_query"),
            (
                "/test?limit=0",
                StatusCode::UNPROCESSABLE_ENTITY,
                "validation_error",
            ),
        ] {
            let response = app
                .clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), expected_status);
            let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["code"], expected_code);
            assert!(body["message"].is_string());
            if expected_code == "validation_error" {
                assert_eq!(body["errors"]["limit"][0]["code"], "range");
            }
        }
    }
}
