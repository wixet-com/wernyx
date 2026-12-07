//! `#[wx_api::endpoint]`: the documented security, parameters and request body are the ones the
//! handler's extractors apply.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tower::ServiceExt;
use utoipa::ToSchema;
use validator::Validate;
use wx_api::{
    Application,
    auth::{AuthService, AuthenticatedUser, CurrentUser, OptionalUser, testing},
    axum::{
        body::Body,
        http::{Request, StatusCode},
    },
    http::{ValidatedJson, ValidatedPath, ValidatedQuery},
    input::IdRequest,
    pagination::ListQuery,
    utoipa_axum::router::OpenApiRouter,
};

#[derive(Clone)]
struct User;

impl AuthenticatedUser for User {
    fn id(&self) -> uuid::Uuid {
        uuid::Uuid::nil()
    }

    fn email(&self) -> &str {
        "ana@example.test"
    }
}

#[wx_api::endpoint]
#[utoipa::path(get, path = "/me", responses((status = 200, body = String)))]
async fn me(CurrentUser(user): CurrentUser<User>) -> String {
    user.email().to_owned()
}

#[wx_api::endpoint]
#[utoipa::path(get, path = "/greeting", responses((status = 200, body = String)))]
async fn greeting(OptionalUser(user): wx_api::auth::OptionalUser<User>) -> String {
    match user {
        Some(user) => format!("Hello {}", user.email()),
        None => "Hello".to_owned(),
    }
}

#[wx_api::endpoint]
#[utoipa::path(get, path = "/ping", responses((status = 204)))]
async fn ping() -> StatusCode {
    StatusCode::NO_CONTENT
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
enum Sort {
    #[default]
    Id,
}

#[wx_api::dto]
#[derive(Deserialize, ToSchema, Validate)]
struct Rename {
    #[validate(length(min = 1, max = 10))]
    name: String,
}

#[wx_api::endpoint]
#[utoipa::path(put, path = "/items/{id}", responses((status = 200, body = String)))]
async fn rename(
    ValidatedPath(path): ValidatedPath<IdRequest>,
    ValidatedQuery(query): ValidatedQuery<ListQuery<Sort>>,
    ValidatedJson(body): ValidatedJson<Rename>,
) -> String {
    format!("{} {} {}", path.id, query.page.limit, body.name)
}

fn router(auth: AuthService<User>) -> wx_api::axum::Router {
    let router = OpenApiRouter::new()
        .routes(wx_api::routes!(me))
        .routes(wx_api::routes!(greeting))
        .routes(wx_api::routes!(ping))
        .routes(wx_api::routes!(rename))
        .with_state(auth);
    Application::from_router(wx_api::service_info!(), router).into_router()
}

async fn get(router: wx_api::axum::Router, uri: &str) -> (StatusCode, Vec<u8>) {
    let response = router
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = wx_api::axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, body.to_vec())
}

#[tokio::test]
async fn security_is_documented_from_the_user_extractor() {
    let (_, body) = get(router(testing::anonymous()), "/openapi.json").await;
    let document: Value = serde_json::from_slice(&body).unwrap();
    let operation = |path: &str| document["paths"][path]["get"].clone();

    assert_eq!(operation("/me")["security"], json!([{ "bearerAuth": [] }]));
    assert_eq!(
        operation("/greeting")["security"],
        json!([{}, { "bearerAuth": [] }])
    );
    assert!(operation("/ping")["security"].is_null());

    // The scheme the macro names is the one `Application` defines.
    assert_eq!(
        document["components"]["securitySchemes"]["bearerAuth"]["scheme"],
        "bearer"
    );
    // An invalid credential is `401` also with `OptionalUser`, so both document it.
    for path in ["/me", "/greeting"] {
        for status in ["401", "403"] {
            assert!(
                operation(path)["responses"][status].is_object(),
                "{path} {status}"
            );
        }
    }
    assert!(operation("/ping")["responses"]["401"].is_null());
}

#[tokio::test]
async fn the_documented_security_is_the_applied_one() {
    let anonymous = router(testing::anonymous());
    assert_eq!(
        get(anonymous.clone(), "/me").await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        get(anonymous.clone(), "/greeting").await,
        (StatusCode::OK, b"Hello".to_vec())
    );
    assert_eq!(get(anonymous, "/ping").await.0, StatusCode::NO_CONTENT);

    let authenticated = router(testing::authenticated(User));
    assert_eq!(
        get(authenticated, "/me").await,
        (StatusCode::OK, b"ana@example.test".to_vec())
    );
}

#[tokio::test]
async fn params_and_body_are_documented_from_the_validated_extractors() {
    let (_, body) = get(router(testing::anonymous()), "/openapi.json").await;
    let document: Value = serde_json::from_slice(&body).unwrap();
    let operation = &document["paths"]["/items/{id}"]["put"];
    let parameters: Vec<(&str, &str)> = operation["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|parameter| {
            (
                parameter["name"].as_str().unwrap(),
                parameter["in"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        parameters,
        [
            ("id", "path"),
            ("limit", "query"),
            ("after", "query"),
            ("sort", "query"),
            ("direction", "query"),
        ]
    );
    assert_eq!(
        operation["requestBody"]["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/Rename"
    );
    assert_eq!(operation["requestBody"]["required"], true);
    // The core error responses follow from what the macro documented.
    for status in ["400", "413", "415", "422"] {
        assert!(operation["responses"][status].is_object(), "{status}");
    }
}

mod list_items {
    #[wx_api::endpoint]
    #[utoipa::path(get, path = "/items", responses((status = 204)))]
    pub async fn handler() {}
}

mod create_item {
    #[wx_api::endpoint]
    #[utoipa::path(post, path = "/items", responses((status = 204)))]
    pub async fn handler() {}
}

#[tokio::test]
async fn handlers_are_identified_by_their_module() {
    let router =
        OpenApiRouter::new().routes(wx_api::routes!(list_items::handler, create_item::handler));
    let (_, body) = get(
        Application::from_router(wx_api::service_info!(), router).into_router(),
        "/openapi.json",
    )
    .await;
    let document: Value = serde_json::from_slice(&body).unwrap();
    let item = &document["paths"]["/items"];
    assert_eq!(item["get"]["operationId"], "list_items");
    assert_eq!(item["post"]["operationId"], "create_item");
    // Other functions keep their name, utoipa's default.
    let (_, openapi) = OpenApiRouter::<()>::new()
        .routes(wx_api::routes!(ping))
        .split_for_parts();
    assert_eq!(
        openapi.paths.paths["/ping"]
            .get
            .as_ref()
            .unwrap()
            .operation_id
            .as_deref(),
        Some("ping")
    );
}

#[wx_api::endpoint]
#[utoipa::path(get, path = "/a", operation_id = "same", responses((status = 204)))]
async fn first() {}

#[wx_api::endpoint]
#[utoipa::path(get, path = "/b", operation_id = "same", responses((status = 204)))]
async fn second() {}

#[test]
#[should_panic(expected = "`GET /a` and `GET /b` share the operationId `same`")]
fn duplicate_operation_ids_are_rejected_when_the_application_is_built() {
    let router = OpenApiRouter::new()
        .routes(wx_api::routes!(first))
        .routes(wx_api::routes!(second));
    let _ = Application::from_router(wx_api::service_info!(), router);
}
