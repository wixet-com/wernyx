//! Common HTTP conventions, with no business logic.

use std::collections::BTreeMap;

use axum::{
    Json,
    body::Bytes,
    extract::{
        FromRequest, FromRequestParts, Query, Request,
        rejection::{JsonRejection, MissingJsonContentType, QueryRejection},
    },
    http::StatusCode,
    response::{IntoResponse, Response},
};
use axum_valid::{Valid, ValidationRejection};
use serde::{
    Serialize,
    de::{DeserializeOwned, IgnoredAny},
};
use utoipa::ToSchema;
use validator::{Validate, ValidationErrors, ValidationErrorsKind};

/// Name of the bearer security scheme. `#[wx_api::endpoint]` writes it in the `security` of
/// the operations whose handler extracts the user; `tests/endpoint.rs` checks both agree.
const BEARER_SCHEME: &str = "bearerAuth";

/// `bearerAuth` security scheme (HTTP bearer, JWT).
///
/// [`Application`](crate::Application) adds it to the document when an operation requires it,
/// so modules do not need to declare it; it stays available for documents built elsewhere.
pub struct BearerAuth;

impl utoipa::Modify for BearerAuth {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
        openapi
            .components
            .get_or_insert_with(Default::default)
            .add_security_scheme(
                BEARER_SCHEME,
                SecurityScheme::Http(
                    HttpBuilder::new()
                        .scheme(HttpAuthScheme::Bearer)
                        .bearer_format("JWT")
                        .build(),
                ),
            );
    }
}

/// Adds the `bearerAuth` scheme if an operation requires it and the document does not define it.
pub(crate) fn add_bearer_scheme_if_used(openapi: &mut utoipa::openapi::OpenApi) {
    let defined = openapi
        .components
        .as_ref()
        .is_some_and(|components| components.security_schemes.contains_key(BEARER_SCHEME));
    if !defined && requires_bearer_anywhere(openapi) {
        utoipa::Modify::modify(&BearerAuth, openapi);
    }
}

fn requires_bearer_anywhere(openapi: &utoipa::openapi::OpenApi) -> bool {
    openapi.paths.paths.values().any(|item| {
        [
            &item.get,
            &item.put,
            &item.post,
            &item.delete,
            &item.options,
            &item.head,
            &item.patch,
            &item.trace,
        ]
        .into_iter()
        .flatten()
        .filter_map(|operation| operation.security.as_ref())
        .any(|requirements| requires_bearer(requirements))
    })
}

/// Whether one of the security alternatives uses the `bearerAuth` scheme.
pub(crate) fn requires_bearer(
    requirements: &[utoipa::openapi::security::SecurityRequirement],
) -> bool {
    // `SecurityRequirement` does not expose its schemes; its JSON form does.
    requirements.iter().any(|requirement| {
        serde_json::to_value(requirement).is_ok_and(|value| value.get(BEARER_SCHEME).is_some())
    })
}

/// One problem with a value of the request.
#[derive(Debug, Serialize, ToSchema)]
#[non_exhaustive]
pub struct ValidationIssue {
    /// Stable identifier of the rule: `length`, `range`, `email`, `required`, `invalid_type`…
    pub code: String,
    /// Human-readable text, in English; show your own text for known codes.
    pub message: String,
    /// Only with `length` and `range`: the limits of the broken rule, to state them in the
    /// client's text ("At most 100 characters"). Left out for other codes.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub params: Option<IssueParams>,
}

/// The limits of a broken `length` or `range` rule, as declared in the code. Only the limits
/// the rule sets are present; the received value never is.
#[derive(Debug, Default, Serialize, ToSchema)]
#[schema(
    description = "The limits of the broken rule. For `length`, counted in characters \
                        (or items, for a list); for `range`, the allowed values."
)]
#[non_exhaustive]
pub struct IssueParams {
    /// Lowest allowed length or value.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = f64, nullable = false)]
    pub min: Option<serde_json::Number>,
    /// Highest allowed length or value.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = f64, nullable = false)]
    pub max: Option<serde_json::Number>,
    /// `length` only: the exact length required.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = f64, nullable = false)]
    pub equal: Option<serde_json::Number>,
    /// `range` only: the value must be greater than this one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = f64, nullable = false)]
    pub exclusive_min: Option<serde_json::Number>,
    /// `range` only: the value must be less than this one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = f64, nullable = false)]
    pub exclusive_max: Option<serde_json::Number>,
}

impl IssueParams {
    /// The limits of a broken built-in `length` or `range` rule; `None` for any other rule,
    /// whose parameters may hold anything (a custom validator's, or the received `value`).
    fn of(issue: &validator::ValidationError) -> Option<Self> {
        if !matches!(issue.code.as_ref(), "length" | "range") {
            return None;
        }
        let limit = |name: &str| match issue.params.get(name) {
            Some(serde_json::Value::Number(number)) => Some(number.clone()),
            _ => None,
        };
        let params = Self {
            min: limit("min"),
            max: limit("max"),
            equal: limit("equal"),
            exclusive_min: limit("exclusive_min"),
            exclusive_max: limit("exclusive_max"),
        };
        let empty = params.min.is_none()
            && params.max.is_none()
            && params.equal.is_none()
            && params.exclusive_min.is_none()
            && params.exclusive_max.is_none();
        (!empty).then_some(params)
    }
}

/// Body of every error response.
#[derive(Debug, Serialize, ToSchema)]
#[schema(
    description = "Body of every error response. `code` is stable and identifies the \
                        case; `message` is human-readable, in English."
)]
#[non_exhaustive]
pub struct ApiErrorResponse {
    pub code: String,
    pub message: String,
    /// Only with `422 validation_error`: the problems of each value, keyed by its path in the
    /// request (`name`, `address.city`, `items[0].name`); `__all__` holds those of the whole
    /// request. It is left out in every other error.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub errors: Option<BTreeMap<String, Vec<ValidationIssue>>>,
}

#[derive(Debug)]
#[non_exhaustive]
pub enum ApiError {
    NotFound,
    Unauthorized,
    Forbidden,
    /// `403` for a valid identity without a local user (no account yet, or not linked):
    /// [`UserResolver`](crate::auth::UserResolver) returned `None`. The client can offer to
    /// sign up instead of showing "access denied".
    AccountNotLinked,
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
            Self::AccountNotLinked => (
                StatusCode::FORBIDDEN,
                "account_not_linked",
                "The identity has no linked local account",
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
                    // Same shape as a broken `validator` rule: the client shows both by field.
                    StatusCode::UNPROCESSABLE_ENTITY => {
                        return (
                            status,
                            ApiErrorResponse {
                                code: "validation_error".into(),
                                message: "Invalid input data".into(),
                                errors: Some(data_errors(&rejection)),
                            },
                        );
                    }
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
                        .map(|issue| {
                            if is_blank_required(issue) {
                                ValidationIssue {
                                    code: "required".into(),
                                    message: "This field is required".into(),
                                    params: None,
                                }
                            } else {
                                ValidationIssue {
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
                                    params: IssueParams::of(issue),
                                }
                            }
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

/// Whether a broken `length` rule is a blank string under a minimum of at least 1: for the
/// client that is a required field left empty (inputs are trimmed first), so it is reported as
/// `required`, like a missing field, instead of `length`.
fn is_blank_required(issue: &validator::ValidationError) -> bool {
    issue.code == "length"
        && issue.params.get("value").and_then(|value| value.as_str()) == Some("")
        && issue
            .params
            .get("min")
            .and_then(|min| min.as_u64())
            .is_some_and(|min| min >= 1)
}

/// The value of a JSON body that did not match its type, keyed by its path, as
/// [`collect_validation_errors`] keys a broken rule. A missing or unknown field is keyed by the
/// field; an error of the whole body (`"text"` where an object is expected) by `__all__`.
///
/// The message never repeats the received value: serde's text does (`invalid type: string
/// "…"`), so only its kind is kept.
fn data_errors(rejection: &JsonRejection) -> BTreeMap<String, Vec<ValidationIssue>> {
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(rejection);
    let error = std::iter::from_fn(|| {
        let error = source?;
        source = error.source();
        Some(error)
    })
    .find_map(|error| error.downcast_ref::<serde_path_to_error::Error<serde_json::Error>>());
    let (path, text) = match error {
        Some(error) => (json_path(error.path()), error.inner().to_string()),
        // axum always keeps the path; without it, the error is still reported.
        None => (String::new(), String::new()),
    };
    // serde reports a missing field at its struct; an unknown one is already in the path.
    let field = text
        .strip_prefix("missing field `")
        .and_then(|rest| rest.split_once('`'))
        .map(|(field, _)| field);
    let path = match (field, path.is_empty()) {
        (Some(field), true) => field.to_owned(),
        (Some(field), false) => format!("{path}.{field}"),
        (None, true) => "__all__".to_owned(),
        (None, false) => path,
    };
    let (code, message) = if text.starts_with("missing field") {
        ("required", "This field is required")
    } else if text.starts_with("unknown field") {
        ("unknown_field", "Unknown field")
    } else if text.starts_with("invalid type") || text.starts_with("expected value") {
        // `expected value`: a JSON value of the wrong kind for an enum, reported by serde_json
        // as a syntax error (see `ValidatedJson`).
        ("invalid_type", "Invalid type")
    } else if text.starts_with("unknown variant") {
        ("invalid_value", "Not one of the allowed values")
    } else {
        ("invalid_value", "Invalid value")
    };
    BTreeMap::from([(
        path,
        vec![ValidationIssue {
            code: code.into(),
            message: message.into(),
            params: None,
        }],
    )])
}

/// `address.city`, `items[0].name`: the syntax of `validator` paths.
fn json_path(path: &serde_path_to_error::Path) -> String {
    use serde_path_to_error::Segment;
    let mut text = String::new();
    for segment in path.iter() {
        match segment {
            Segment::Seq { index } => text.push_str(&format!("[{index}]")),
            Segment::Map { key } | Segment::Enum { variant: key } => {
                if !text.is_empty() {
                    text.push('.');
                }
                text.push_str(key);
            }
            Segment::Unknown => {}
        }
    }
    text
}

/// A JSON body deserialized as `T` and validated with its `validator` rules.
///
/// It reads the body as axum's `Json` does (`Content-Type`, body limit) and answers with the
/// common envelope: `415`, `413` and `400 invalid_json` for a body that is not JSON, and
/// `422 validation_error` by field for JSON whose values do not fit `T` or break its rules.
pub struct ValidatedJson<T>(pub T);

impl<S, T> FromRequest<S> for ValidatedJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned + Validate,
{
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        if !json_content_type(request.headers()) {
            return Err(ApiError::InvalidJson(
                MissingJsonContentType::default().into(),
            ));
        }
        let bytes = Bytes::from_request(request, state)
            .await
            .map_err(|rejection| ApiError::InvalidJson(rejection.into()))?;
        let value = match Json::<T>::from_bytes(&bytes) {
            Ok(Json(value)) => value,
            // serde_json reports a valid value of the wrong kind for an enum (`null`, a number)
            // as a syntax error. The body is JSON, so it is a value of a field, like any other.
            Err(rejection @ JsonRejection::JsonSyntaxError(_))
                if serde_json::from_slice::<IgnoredAny>(&bytes).is_ok() =>
            {
                return Err(ApiError::Validation(validation_errors(data_errors(
                    &rejection,
                ))));
            }
            Err(rejection) => return Err(ApiError::InvalidJson(rejection)),
        };
        value.validate().map_err(ApiError::Validation)?;
        Ok(Self(value))
    }
}

/// Whether the `Content-Type` is JSON (`application/json`, `application/*+json`), as axum's
/// `Json` checks it.
fn json_content_type(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<mime::Mime>().ok())
        .is_some_and(|mime| {
            mime.type_() == "application"
                && (mime.subtype() == "json" || mime.suffix().is_some_and(|name| name == "json"))
        })
}

/// The issues of [`data_errors`] as `validator` errors, keyed by their whole path.
fn validation_errors(fields: BTreeMap<String, Vec<ValidationIssue>>) -> ValidationErrors {
    ValidationErrors(
        fields
            .into_iter()
            .map(|(path, issues)| {
                let issues = issues
                    .into_iter()
                    .map(|issue| validator::ValidationError {
                        code: issue.code.into(),
                        message: Some(issue.message.into()),
                        params: Default::default(),
                    })
                    .collect();
                (path.into(), ValidationErrorsKind::Field(issues))
            })
            .collect(),
    )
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

/// Path parameters with the common error envelope: a value that does not parse (an ID that is
/// not a UUID) responds `400 invalid_path`, and one that fails its `validator` rules `422
/// validation_error`. Axum's `Path` would answer the first case with plain text.
pub struct ValidatedPath<T>(pub T);

impl<S, T> FromRequestParts<S> for ValidatedPath<T>
where
    S: Send + Sync,
    T: DeserializeOwned + Validate + Send,
{
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        let axum::extract::Path(value) = axum::extract::Path::<T>::from_request_parts(parts, state)
            .await
            .map_err(|_| ApiError::BadRequest {
                code: "invalid_path",
                message: "Invalid path parameters",
            })?;
        value.validate().map_err(ApiError::Validation)?;
        Ok(Self(value))
    }
}

/// The `409` response of an operation, from its [`ConflictCode`]s: one type, or a tuple of up
/// to six, listed in `#[utoipa::path(responses(...))]`.
///
/// The response documents each `code` in its `ApiErrorResponse` schema (an `enum` that client
/// generators turn into a type) and its message in the description.
///
/// ```
/// use wx_api::application::{ApplicationError, ConflictCode};
/// use wx_api::http::{ApiError, Conflicts, ValidatedPath};
/// use wx_api::input::IdRequest;
///
/// pub struct UserInUse;
///
/// impl ConflictCode for UserInUse {
///     const CODE: &'static str = "user_in_use";
///     const MESSAGE: &'static str = "The user has associated data and cannot be deleted";
/// }
///
/// #[wx_api::endpoint]
/// #[utoipa::path(
///     delete,
///     path = "/users/{id}",
///     responses((status = 204, description = "User deleted"), Conflicts<UserInUse>)
/// )]
/// async fn delete_user(ValidatedPath(_request): ValidatedPath<IdRequest>) -> Result<(), ApiError> {
///     Err(ApplicationError::from(UserInUse).into())
/// }
/// ```
///
/// [`ConflictCode`]: crate::application::ConflictCode
pub struct Conflicts<C>(std::marker::PhantomData<C>);

/// One [`ConflictCode`](crate::application::ConflictCode) or a tuple of them; see [`Conflicts`].
pub trait ConflictCodes {
    /// `(code, message)` of each case, in order.
    fn cases() -> Vec<(&'static str, &'static str)>;
}

impl<C: crate::application::ConflictCode> ConflictCodes for C {
    fn cases() -> Vec<(&'static str, &'static str)> {
        vec![(C::CODE, C::MESSAGE)]
    }
}

macro_rules! conflict_tuples {
    ($($name:ident),+) => {
        impl<$($name: crate::application::ConflictCode),+> ConflictCodes for ($($name,)+) {
            fn cases() -> Vec<(&'static str, &'static str)> {
                vec![$(($name::CODE, $name::MESSAGE)),+]
            }
        }
    };
}
conflict_tuples!(A);
conflict_tuples!(A, B);
conflict_tuples!(A, B, C);
conflict_tuples!(A, B, C, D);
conflict_tuples!(A, B, C, D, E);
conflict_tuples!(A, B, C, D, E, F);

impl<C: ConflictCodes> utoipa::IntoResponses for Conflicts<C> {
    fn responses() -> BTreeMap<String, utoipa::openapi::RefOr<utoipa::openapi::Response>> {
        let cases = C::cases();
        let description = cases
            .iter()
            .map(|(code, message)| format!("`{code}`: {message}"))
            .collect::<Vec<_>>()
            .join("; ");
        let codes = cases.iter().map(|(code, _)| *code);
        BTreeMap::from([(
            "409".to_owned(),
            utoipa::openapi::RefOr::T(error_response(&description, coded_error_schema(codes))),
        )])
    }
}

/// An error response with `schema` as its JSON body.
pub(crate) fn error_response(
    description: &str,
    schema: impl Into<utoipa::openapi::RefOr<utoipa::openapi::Schema>>,
) -> utoipa::openapi::Response {
    use utoipa::openapi::{ContentBuilder, ResponseBuilder};
    ResponseBuilder::new()
        .description(description)
        .content(
            "application/json",
            ContentBuilder::new().schema(Some(schema)).build(),
        )
        .build()
}

/// `ApiErrorResponse` whose `code` is one of `codes`.
pub(crate) fn coded_error_schema<'a>(
    codes: impl IntoIterator<Item = &'a str>,
) -> utoipa::openapi::Schema {
    use utoipa::openapi::{AllOfBuilder, ObjectBuilder, Ref, Type, schema::SchemaType};
    let codes: Vec<&str> = codes.into_iter().collect();
    AllOfBuilder::new()
        .item(Ref::from_schema_name(ApiErrorResponse::name()))
        .item(
            ObjectBuilder::new()
                .schema_type(SchemaType::new(Type::Object))
                .property(
                    "code",
                    ObjectBuilder::new()
                        .schema_type(SchemaType::new(Type::String))
                        .enum_values(Some(codes)),
                )
                .required("code"),
        )
        .into()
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
        assert_eq!(body["errors"]["child.name"][0]["code"], "length");
        assert_eq!(
            body["errors"]["child.name"][0]["message"],
            "Must be between 1 and 3 characters"
        );
        // The limits of the rule, as integers, so the client can state them; never the value.
        assert_eq!(
            body["errors"]["child.name"][0]["params"],
            json!({"min": 1, "max": 3})
        );
        // A blank required string is a required field left empty, as when it is missing.
        assert_eq!(
            body["errors"]["children[0].name"],
            json!([{"code": "required", "message": "This field is required"}])
        );
        assert!(!body.to_string().contains("sensitive-value"));
        assert!(!body.to_string().contains("\"value\""));
    }

    #[test]
    fn issue_params_carry_only_the_limits_of_length_and_range() {
        #[derive(Validate)]
        struct Limits {
            #[validate(length(equal = 2))]
            code: String,
            #[validate(range(min = 1, max = 100))]
            limit: u32,
            #[validate(range(exclusive_min = 0.0))]
            price: f64,
            #[validate(email)]
            email: String,
        }
        let errors = Limits {
            code: "abc".into(),
            limit: 500,
            price: 0.0,
            email: "secret-value".into(),
        }
        .validate()
        .unwrap_err();
        let mut fields = BTreeMap::new();
        collect_validation_errors(&errors, "", &mut fields);
        let params = |field: &str| serde_json::to_value(&fields[field][0].params).unwrap();
        assert_eq!(params("code"), json!({"equal": 2}));
        assert_eq!(params("limit"), json!({"min": 1, "max": 100}));
        assert_eq!(params("price"), json!({"exclusive_min": 0.0}));
        // Other rules have no limits; their parameters (the received value) are never sent.
        assert_eq!(params("email"), Value::Null);
        assert!(
            !serde_json::to_string(&fields)
                .unwrap()
                .contains("secret-value")
        );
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
    async fn json_values_of_the_wrong_type_are_reported_by_field() {
        let app = Router::new().route(
            "/test",
            post(|ValidatedJson(_): ValidatedJson<NestedRequest>| async { StatusCode::CREATED }),
        );
        for (data, path, code) in [
            (json!({"children": []}), "child", "required"),
            (
                json!({"child": {}, "children": []}),
                "child.name",
                "required",
            ),
            (
                json!({"child": {"name": "a"}, "children": [{"name": "sensitive-value"}, {"name": 42}]}),
                "children[1].name",
                "invalid_type",
            ),
            (
                json!({"child": "sensitive-value", "children": []}),
                "child",
                "invalid_type",
            ),
            (json!("sensitive-value"), "__all__", "invalid_type"),
        ] {
            let request = Request::builder()
                .method("POST")
                .uri("/test")
                .header("content-type", "application/json")
                .body(Body::from(data.to_string()))
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(
                response.status(),
                StatusCode::UNPROCESSABLE_ENTITY,
                "{data}"
            );
            let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["code"], "validation_error", "{data}");
            assert_eq!(body["errors"][path][0]["code"], code, "{data}: {body}");
            assert_eq!(body["errors"].as_object().unwrap().len(), 1, "{body}");
            assert!(!body.to_string().contains("sensitive-value"), "{body}");
        }
    }

    #[tokio::test]
    async fn json_values_of_the_wrong_kind_for_an_enum_are_reported_by_field() {
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum Language {
            En,
        }
        #[derive(Deserialize, Validate)]
        #[allow(dead_code)]
        struct Profile {
            // A change's field: it may be left out, but `null` is rejected.
            #[serde(default, deserialize_with = "crate::input::non_null")]
            language: Option<Language>,
            #[serde(default)]
            languages: Vec<Language>,
        }
        let app = Router::new().route(
            "/test",
            post(|ValidatedJson(_): ValidatedJson<Profile>| async { StatusCode::OK }),
        );
        let send = |data: String| {
            let app = app.clone();
            async move {
                let request = Request::builder()
                    .method("POST")
                    .uri("/test")
                    .header("content-type", "application/json")
                    .body(Body::from(data))
                    .unwrap();
                let response = app.oneshot(request).await.unwrap();
                let status = response.status();
                let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
                (
                    status,
                    serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null),
                )
            }
        };
        // serde_json reports these as syntax errors; the body is JSON, so they are `422`.
        for (data, path, code) in [
            (json!({"language": null}), "language", "invalid_type"),
            (json!({"language": 7}), "language", "invalid_type"),
            (json!({"language": true}), "language", "invalid_type"),
            (json!({"language": ["en"]}), "language", "invalid_type"),
            (
                json!({"languages": ["en", null]}),
                "languages[1]",
                "invalid_type",
            ),
            (json!({"language": "fr"}), "language", "invalid_value"),
        ] {
            let (status, body) = send(data.to_string()).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{data}: {body}");
            assert_eq!(body["code"], "validation_error", "{data}");
            assert_eq!(body["errors"][path][0]["code"], code, "{data}: {body}");
            assert_eq!(body["errors"].as_object().unwrap().len(), 1, "{body}");
        }
        assert_eq!(
            send(json!({"language": "en"}).to_string()).await.0,
            StatusCode::OK
        );
        // What is not JSON is still `400 invalid_json`.
        for data in [r#"{"language": }"#, r#"{"language": "en"} trailing"#, ""] {
            let (status, body) = send(data.to_owned()).await;
            assert_eq!(
                (status, body["code"].as_str()),
                (StatusCode::BAD_REQUEST, Some("invalid_json")),
                "{data}"
            );
        }
    }

    #[tokio::test]
    async fn blank_required_strings_are_required_and_other_lengths_are_not() {
        #[derive(Deserialize, Validate)]
        struct Changes {
            #[serde(default, deserialize_with = "crate::input::trim_some")]
            #[validate(length(min = 1, max = 3))]
            name: Option<String>,
            #[serde(default)]
            #[validate(length(max = 3))]
            note: Option<String>,
            #[serde(default)]
            #[validate(length(min = 1))]
            tags: Vec<String>,
        }
        let app = Router::new().route(
            "/test",
            post(|ValidatedJson(_): ValidatedJson<Changes>| async { StatusCode::OK }),
        );
        for (data, path, code) in [
            (json!({"name": "   "}), "name", "required"),
            (json!({"name": "long"}), "name", "length"),
            // Without a minimum, a blank string is valid; a long one breaks `length`.
            (json!({"note": "long"}), "note", "length"),
            // An empty list is not a blank string.
            (json!({"tags": []}), "tags", "length"),
        ] {
            let request = Request::builder()
                .method("POST")
                .uri("/test")
                .header("content-type", "application/json")
                .body(Body::from(data.to_string()))
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(
                response.status(),
                StatusCode::UNPROCESSABLE_ENTITY,
                "{data}"
            );
            let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["errors"][path][0]["code"], code, "{data}: {body}");
        }
    }

    #[tokio::test]
    async fn unknown_fields_are_reported_by_field() {
        #[derive(Deserialize, Validate)]
        #[serde(deny_unknown_fields)]
        #[allow(dead_code)]
        struct Strict {
            name: String,
        }
        let app = Router::new().route(
            "/test",
            post(|ValidatedJson(_): ValidatedJson<Strict>| async { StatusCode::CREATED }),
        );
        let request = Request::builder()
            .method("POST")
            .uri("/test")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"name": "a", "nmae": "b"}"#))
            .unwrap();
        let response = app.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["errors"]["nmae"][0]["code"], "unknown_field", "{body}");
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
