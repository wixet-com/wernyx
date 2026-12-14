//! Authentication services for router tests (feature `test-util`, only in
//! `[dev-dependencies]`).
//!
//! They replace the real provider without touching the extractors:
//! [`CurrentUser`](super::CurrentUser) and [`OptionalUser`](super::OptionalUser) behave the same
//! as in production.
//!
//! ```
//! # #[derive(Clone)] struct User;
//! # impl wernyx::auth::AuthenticatedUser for User {
//! #     fn id(&self) -> uuid::Uuid { uuid::Uuid::nil() }
//! #     fn email(&self) -> &str { "" }
//! # }
//! use wernyx::auth::testing;
//!
//! let anonymous = testing::anonymous::<User>();   // CurrentUser → 401, OptionalUser → None
//! let ana = testing::authenticated(User);         // CurrentUser → User
//! ```

use axum::{
    body::Body,
    http::{Method, Request, StatusCode, request::Parts},
};
use serde_json::Value;
use tower::ServiceExt;
use utoipa_axum::router::OpenApiRouter;

use super::{AuthIdentity, AuthService, AuthenticatedUser, AuthenticationProvider, UserResolver};
use crate::http::ApiError;

/// No request carries an identity.
pub fn anonymous<U: AuthenticatedUser>() -> AuthService<U> {
    AuthService::new(Fixed(None), Linked::<U>(None))
}

/// All requests are authenticated and linked to `user`.
pub fn authenticated<U: AuthenticatedUser>(user: U) -> AuthService<U> {
    AuthService::new(Fixed(Some(identity())), Linked(Some(user)))
}

/// All requests carry a valid identity without a local user (`403` in
/// [`CurrentUser`](super::CurrentUser)).
pub fn unlinked<U: AuthenticatedUser>() -> AuthService<U> {
    AuthService::new(Fixed(Some(identity())), Linked::<U>(None))
}

/// Checks that every operation of the router that requires a user answers `401` without
/// credentials and `403` with an identity that has no local user, and returns them
/// (`"DELETE /products/{id}"`), so the test can assert that none was left out.
///
/// The operations are read from the router's OpenAPI: those whose `security` comes from
/// [`CurrentUser`](super::CurrentUser) (`#[wernyx::endpoint]` derives it from the signature).
/// Optional ([`OptionalUser`](super::OptionalUser)) and public operations are skipped. Path
/// parameters are replaced with the nil UUID; the request has no body, because the user is
/// extracted before the input.
///
/// ```
/// # #[derive(Clone)] struct User;
/// # impl wernyx::auth::AuthenticatedUser for User {
/// #     fn id(&self) -> uuid::Uuid { uuid::Uuid::nil() }
/// #     fn email(&self) -> &str { "" }
/// # }
/// use wernyx::auth::{AuthService, CurrentUser, testing};
/// use wernyx::utoipa_axum::router::OpenApiRouter;
///
/// #[wernyx::endpoint]
/// #[utoipa::path(delete, path = "/items/{id}", responses((status = 204)))]
/// async fn delete_item(CurrentUser(_user): CurrentUser<User>) {}
///
/// fn router(auth: AuthService<User>) -> OpenApiRouter {
///     OpenApiRouter::new().routes(wernyx::routes!(delete_item)).with_state(auth)
/// }
///
/// # tokio::runtime::Runtime::new().unwrap().block_on(async {
/// let checked = testing::assert_user_required(router).await;
/// assert_eq!(checked, ["DELETE /items/{id}"]);
/// # });
/// ```
pub async fn assert_user_required<U, F>(router: F) -> Vec<String>
where
    U: AuthenticatedUser,
    F: Fn(AuthService<U>) -> OpenApiRouter,
{
    let (_, openapi) = router(anonymous()).split_for_parts();
    let document = serde_json::to_value(openapi).expect("OpenAPI serializes");
    let mut checked = Vec::new();
    let mut failures = Vec::new();
    for (path, item) in document["paths"].as_object().into_iter().flatten() {
        for (method, operation) in item.as_object().into_iter().flatten() {
            let Ok(method) = Method::from_bytes(method.to_ascii_uppercase().as_bytes()) else {
                continue;
            };
            if !requires_user(operation) {
                continue;
            }
            let uri = concrete_path(path);
            for (auth, expected) in [
                (anonymous::<U>(), StatusCode::UNAUTHORIZED),
                (unlinked::<U>(), StatusCode::FORBIDDEN),
            ] {
                let (service, _) = router(auth).split_for_parts();
                let request = Request::builder()
                    .method(method.clone())
                    .uri(&uri)
                    .body(Body::empty())
                    .expect("valid request");
                let status = service.oneshot(request).await.expect("infallible").status();
                if status != expected {
                    failures.push(format!("{method} {path}: {status}, expected {expected}"));
                }
            }
            checked.push(format!("{method} {path}"));
        }
    }
    assert!(
        failures.is_empty(),
        "operations that require a user answered otherwise:\n{}",
        failures.join("\n")
    );
    checked
}

/// The operations of an OpenAPI document that answer without credentials (`"GET /users"`),
/// sorted: public ones (no `security`) and those with an
/// [`OptionalUser`](super::OptionalUser).
///
/// A handler without [`CurrentUser`](super::CurrentUser) is public, and nothing else shows it.
/// Compare the result with an explicit list in a test over the whole application, so that an
/// operation opened by mistake fails the test instead of reaching production.
///
/// ```
/// # #[derive(Clone)] struct User;
/// # impl wernyx::auth::AuthenticatedUser for User {
/// #     fn id(&self) -> uuid::Uuid { uuid::Uuid::nil() }
/// #     fn email(&self) -> &str { "" }
/// # }
/// use wernyx::auth::{AuthService, CurrentUser, testing};
/// use wernyx::utoipa_axum::router::OpenApiRouter;
///
/// #[wernyx::endpoint]
/// #[utoipa::path(get, path = "/status", responses((status = 200)))]
/// async fn status() {}
///
/// #[wernyx::endpoint]
/// #[utoipa::path(delete, path = "/items/{id}", responses((status = 204)))]
/// async fn delete_item(CurrentUser(_user): CurrentUser<User>) {}
///
/// let router: OpenApiRouter = OpenApiRouter::new()
///     .routes(wernyx::routes!(status))
///     .routes(wernyx::routes!(delete_item))
///     .with_state(testing::anonymous::<User>());
/// assert_eq!(testing::anonymous_operations(router.get_openapi()), ["GET /status"]);
/// ```
pub fn anonymous_operations(openapi: &utoipa::openapi::OpenApi) -> Vec<String> {
    let document = serde_json::to_value(openapi).expect("OpenAPI serializes");
    let mut operations: Vec<String> = document["paths"]
        .as_object()
        .into_iter()
        .flatten()
        .flat_map(|(path, item)| {
            item.as_object()
                .into_iter()
                .flatten()
                // A path item also holds `parameters`, `summary`...: only its operations count.
                .filter(|(method, _)| OPERATION_METHODS.contains(&method.as_str()))
                .filter(|(_, operation)| !requires_user(operation))
                .map(move |(method, _)| format!("{} {path}", method.to_ascii_uppercase()))
        })
        .collect();
    operations.sort();
    operations
}

/// The fields of an OpenAPI path item that are operations.
const OPERATION_METHODS: &[&str] = &[
    "get", "put", "post", "delete", "options", "head", "patch", "trace",
];

/// Whether the operation's `security` requires a user: present, not empty, and without the
/// empty requirement that marks an optional user.
fn requires_user(operation: &Value) -> bool {
    operation["security"]
        .as_array()
        .is_some_and(|requirements| {
            !requirements.is_empty()
                && requirements
                    .iter()
                    .all(|requirement| requirement.as_object().is_some_and(|r| !r.is_empty()))
        })
}

/// `/products/{id}` → `/products/00000000-0000-0000-0000-000000000000`.
fn concrete_path(path: &str) -> String {
    let mut uri = String::with_capacity(path.len());
    let mut rest = path;
    while let Some(start) = rest.find('{') {
        uri.push_str(&rest[..start]);
        match rest[start..].find('}') {
            Some(end) => {
                uri.push_str("00000000-0000-0000-0000-000000000000");
                rest = &rest[start + end + 1..];
            }
            None => {
                rest = &rest[start..];
                break;
            }
        }
    }
    uri.push_str(rest);
    uri
}

fn identity() -> AuthIdentity {
    AuthIdentity {
        issuer: "https://issuer.test".into(),
        subject: "test-subject".into(),
        profile: None,
    }
}

struct Fixed(Option<AuthIdentity>);

impl AuthenticationProvider for Fixed {
    async fn authenticate(&self, _parts: &Parts) -> Result<Option<AuthIdentity>, ApiError> {
        Ok(self.0.clone())
    }
}

struct Linked<U>(Option<U>);

impl<U: AuthenticatedUser> UserResolver for Linked<U> {
    type User = U;

    async fn resolve(&self, _identity: &AuthIdentity) -> anyhow::Result<Option<U>> {
        Ok(self.0.clone())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{anonymous_operations, concrete_path, requires_user};

    #[test]
    fn only_required_users_are_checked() {
        assert!(requires_user(
            &json!({ "security": [{ "bearerAuth": [] }] })
        ));
        // `OptionalUser`: the empty requirement allows anonymous requests.
        assert!(!requires_user(
            &json!({ "security": [{}, { "bearerAuth": [] }] })
        ));
        assert!(!requires_user(&json!({ "security": [] })));
        assert!(!requires_user(&json!({ "operationId": "health" })));
    }

    #[test]
    fn anonymous_operations_are_the_public_and_optional_ones() {
        let openapi: utoipa::openapi::OpenApi = serde_json::from_value(json!({
            "openapi": "3.1.0",
            "info": { "title": "t", "version": "1" },
            "paths": {
                "/items": {
                    "parameters": [],
                    "get": { "responses": {} },
                    "post": { "responses": {}, "security": [{ "bearerAuth": [] }] }
                },
                "/feed": { "get": { "responses": {}, "security": [{}, { "bearerAuth": [] }] } }
            }
        }))
        .unwrap();
        assert_eq!(anonymous_operations(&openapi), ["GET /feed", "GET /items"]);
    }

    #[test]
    fn path_parameters_become_nil_uuids() {
        assert_eq!(
            concrete_path("/users/{id}/products/{product}"),
            "/users/00000000-0000-0000-0000-000000000000/products/00000000-0000-0000-0000-000000000000"
        );
        assert_eq!(concrete_path("/products"), "/products");
    }
}
