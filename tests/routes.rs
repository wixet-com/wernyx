//! `wx_api::routes!` and `Application::from_router`: routes and OpenAPI come from the same
//! declaration.

use serde::Serialize;
use tower::ServiceExt;
use utoipa::ToSchema;
use wx_api::{
    Application,
    axum::{
        Json,
        body::Body,
        extract::State,
        http::{Request, StatusCode},
    },
    utoipa_axum::router::OpenApiRouter,
};

trait Repository: Clone + Send + Sync + 'static {
    fn name(&self) -> &'static str;
}

#[derive(Clone)]
struct Memory;

impl Repository for Memory {
    fn name(&self) -> &'static str {
        "memory"
    }
}

#[derive(Serialize, ToSchema)]
struct Item {
    name: String,
}

mod features {
    pub mod list {
        use super::super::*;

        #[utoipa::path(
            get,
            path = "/items",
            operation_id = "list_items",
            responses((status = 200, body = Item)),
            security(("bearerAuth" = [])),
            tag = "Items"
        )]
        pub async fn handler<R: Repository>(State(repository): State<R>) -> Json<Item> {
            Json(Item {
                name: repository.name().to_owned(),
            })
        }
    }

    pub mod create {
        use super::super::*;

        #[utoipa::path(post, path = "/items", operation_id = "create_item", responses((status = 201)), tag = "Items")]
        pub async fn handler<R: Repository>(State(_repository): State<R>) -> StatusCode {
            StatusCode::CREATED
        }
    }

    pub mod delete {
        use super::super::*;

        #[utoipa::path(delete, path = "/items/{id}", operation_id = "delete_item", responses((status = 204)), tag = "Items")]
        pub async fn handler<R: Repository>(State(_repository): State<R>) -> StatusCode {
            StatusCode::NO_CONTENT
        }
    }
}

fn router<R: Repository>(repository: R) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(wx_api::routes!(
            features::list::handler::<R>,
            features::create::handler::<R>,
        ))
        .routes(wx_api::routes!(features::delete::handler::<R>))
        .with_state(repository)
}

async fn status(router: wx_api::axum::Router, method: &str, uri: &str) -> StatusCode {
    router
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn generic_handlers_are_served_at_the_documented_method_and_path() {
    let (router, _) = router(Memory).split_for_parts();
    assert_eq!(
        status(router.clone(), "GET", "/items").await,
        StatusCode::OK
    );
    assert_eq!(
        status(router.clone(), "POST", "/items").await,
        StatusCode::CREATED
    );
    assert_eq!(
        status(router.clone(), "DELETE", "/items/1").await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        status(router.clone(), "DELETE", "/items").await,
        StatusCode::METHOD_NOT_ALLOWED
    );
    assert_eq!(
        status(router, "GET", "/items/1").await,
        StatusCode::METHOD_NOT_ALLOWED
    );
}

#[test]
fn the_document_has_each_operation_once_with_its_schemas_and_tags() {
    let (_, openapi) = router(Memory).split_for_parts();
    let document = serde_json::to_value(&openapi).unwrap();
    for (path, method) in [
        ("/items", "get"),
        ("/items", "post"),
        ("/items/{id}", "delete"),
    ] {
        let operation = &document["paths"][path][method];
        assert!(operation.is_object(), "missing {method} {path}");
        assert_eq!(operation["tags"], serde_json::json!(["Items"]));
    }
    assert!(document["components"]["schemas"]["Item"].is_object());
}

#[tokio::test]
async fn application_adds_the_bearer_scheme_when_an_operation_requires_it() {
    let router = Application::from_router(wx_api::service_info!(), router(Memory)).into_router();
    // Every response of the composed application, the document included, is not stored.
    let response = router
        .clone()
        .oneshot(
            Request::get("/openapi.json")
                .body(wx_api::axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.headers()["cache-control"], "no-store");
    let document = openapi_of(router).await;
    assert_eq!(
        document["components"]["securitySchemes"]["bearerAuth"]["scheme"],
        "bearer"
    );

    let public = OpenApiRouter::new()
        .routes(wx_api::routes!(features::create::handler::<Memory>))
        .with_state(Memory);
    let document =
        openapi_of(Application::from_router(wx_api::service_info!(), public).into_router()).await;
    assert!(document["components"]["securitySchemes"]["bearerAuth"].is_null());
}

#[test]
#[should_panic(expected = "all handlers of one call must share the same path")]
fn handlers_with_different_paths_in_one_call_panic() {
    let _: OpenApiRouter<Memory> = OpenApiRouter::new().routes(wx_api::routes!(
        features::list::handler::<Memory>,
        features::delete::handler::<Memory>,
    ));
}

async fn openapi_of(router: wx_api::axum::Router) -> serde_json::Value {
    let response = router
        .oneshot(
            Request::builder()
                .uri("/openapi.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = wx_api::axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    serde_json::from_slice(&body).unwrap()
}

mod documented {
    use serde::Deserialize;
    use utoipa::{IntoParams, ToSchema};
    use validator::Validate;
    use wx_api::axum::http::StatusCode;
    use wx_api::http::{ValidatedJson, ValidatedPath, ValidatedQuery};
    use wx_api::input::IdRequest;

    #[derive(Deserialize, ToSchema, Validate)]
    pub struct Rename {
        #[validate(length(min = 1))]
        pub name: String,
    }

    #[derive(Deserialize, IntoParams, Validate)]
    #[into_params(parameter_in = Query)]
    pub struct Options {
        pub dry_run: Option<bool>,
    }

    /// Body, query and path parameters, protected, with its own `404` and `400`.
    #[utoipa::path(
        put,
        path = "/items/{id}/name",
        params(IdRequest, Options),
        request_body = Rename,
        responses(
            (status = 204, description = "Renamed"),
            (status = 404, description = "Item not found"),
            (status = 500, description = "Rename failed; repeating it is safe"),
        ),
        security(("bearerAuth" = []))
    )]
    pub async fn rename(
        ValidatedPath(_id): ValidatedPath<IdRequest>,
        ValidatedQuery(options): ValidatedQuery<Options>,
        ValidatedJson(_body): ValidatedJson<Rename>,
    ) -> StatusCode {
        match options.dry_run {
            Some(true) => StatusCode::OK,
            _ => StatusCode::NO_CONTENT,
        }
    }

    /// Public, without input.
    #[utoipa::path(get, path = "/ping", responses((status = 204, description = "Alive")))]
    pub async fn ping() -> StatusCode {
        StatusCode::NO_CONTENT
    }
}

fn documented_router() -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(wx_api::routes!(documented::rename))
        .routes(wx_api::routes!(documented::ping))
}

#[test]
fn core_error_responses_are_added_from_what_the_operation_declares() {
    let (_, openapi) = documented_router().split_for_parts();
    let document = serde_json::to_value(&openapi).unwrap();
    let responses = |path: &str, method: &str| {
        let mut statuses: Vec<String> = document["paths"][path][method]["responses"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        statuses.sort();
        statuses
    };
    assert_eq!(
        responses("/items/{id}/name", "put"),
        [
            "204", "400", "401", "403", "404", "413", "415", "422", "500", "503"
        ]
    );
    assert_eq!(responses("/ping", "get"), ["204", "500", "503"]);

    let rename = &document["paths"]["/items/{id}/name"]["put"]["responses"];
    assert_eq!(
        rename["400"]["description"],
        "Invalid request: malformed JSON body, invalid query parameters, invalid path parameters"
    );
    assert_eq!(
        rename["401"]["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/ApiErrorResponse_unauthorized"
    );
    // What the handler declares is kept.
    assert_eq!(rename["404"]["description"], "Item not found");
    assert_eq!(
        rename["500"]["description"],
        "Rename failed; repeating it is safe"
    );
    assert!(
        document["paths"]["/ping"]["get"]["responses"]["503"]["description"]
            .as_str()
            .unwrap()
            .starts_with("Temporarily unavailable (database")
    );
    for schema in [
        "ApiErrorResponse",
        "ValidationIssue",
        "IssueParams",
        "Rename",
    ] {
        assert!(
            document["components"]["schemas"][schema].is_object(),
            "{schema}"
        );
    }
    // The limits are optional numbers, not nullable, so a client types them as `number`.
    let params = &document["components"]["schemas"]["IssueParams"];
    assert_eq!(params["properties"]["max"]["type"], "number", "{params}");
    assert!(params["required"].is_null(), "{params}");
    assert_eq!(
        document["components"]["schemas"]["ValidationIssue"]["properties"]["params"]["$ref"],
        "#/components/schemas/IssueParams"
    );
}

#[tokio::test]
async fn invalid_path_parameters_use_the_common_error_envelope() {
    let (router, _) = documented_router().split_for_parts();
    let response = router
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri("/items/not-a-uuid/name")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"name":"x"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = wx_api::axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["code"], "invalid_path");
}

mod coded {
    use wx_api::{
        application::ConflictCode,
        axum::http::StatusCode,
        http::{ApiErrorResponse, Conflicts},
    };

    pub struct ItemInUse;

    impl ConflictCode for ItemInUse {
        const CODE: &'static str = "item_in_use";
        const MESSAGE: &'static str = "Other items depend on it";
    }

    pub struct ItemLocked;

    impl ConflictCode for ItemLocked {
        const CODE: &'static str = "item_locked";
        const MESSAGE: &'static str = "The item is locked";
    }

    #[utoipa::path(
        delete,
        path = "/items/{id}",
        params(("id" = uuid::Uuid, Path)),
        responses(
            (status = 204, description = "Deleted"),
            (status = 403, description = "Not your item", body = ApiErrorResponse),
            (status = 404, description = "Item not found", body = ApiErrorResponse),
            Conflicts<(ItemInUse, ItemLocked)>,
        ),
        security(("bearerAuth" = []))
    )]
    pub async fn delete() -> StatusCode {
        StatusCode::NO_CONTENT
    }

    #[utoipa::path(
        get,
        path = "/items",
        params(("after" = Option<String>, Query)),
        responses((status = 200, description = "Items"))
    )]
    pub async fn list() -> StatusCode {
        StatusCode::OK
    }

    #[utoipa::path(
        post,
        path = "/items",
        responses(
            (status = 201, description = "Created"),
            (status = 409, description = "`item_in_use`", body = ApiErrorResponse),
        )
    )]
    pub async fn undeclared() -> StatusCode {
        StatusCode::CREATED
    }
}

#[test]
fn every_error_response_lists_its_codes() {
    let (_, openapi) = OpenApiRouter::<()>::new()
        .routes(wx_api::routes!(coded::delete))
        .routes(wx_api::routes!(coded::list))
        .split_for_parts();
    let document = serde_json::to_value(&openapi).unwrap();
    let codes = |path: &str, method: &str, status: &str| {
        let reference = document["paths"][path][method]["responses"][status]["content"]
            ["application/json"]["schema"]["$ref"]
            .as_str()
            .unwrap_or_else(|| panic!("{method} {path} {status}"))
            .to_owned();
        let name = reference.rsplit('/').next().unwrap();
        let schema = &document["components"]["schemas"][name];
        assert_eq!(
            schema["allOf"][0]["$ref"], "#/components/schemas/ApiErrorResponse",
            "{name}"
        );
        assert_eq!(schema["allOf"][1]["required"], serde_json::json!(["code"]));
        let codes: Vec<String> =
            serde_json::from_value(schema["allOf"][1]["properties"]["code"]["enum"].clone())
                .unwrap();
        assert_eq!(name, format!("ApiErrorResponse_{}", codes.join("_or_")));
        codes
    };
    for (status, expected) in [
        ("400", &["invalid_path"][..]),
        ("401", &["unauthorized"]),
        ("403", &["account_not_linked", "forbidden"]),
        ("404", &["not_found"]),
        ("409", &["item_in_use", "item_locked"]),
        ("500", &["internal_error"]),
        (
            "503",
            &[
                "authentication_unavailable",
                "request_timeout",
                "service_unavailable",
            ],
        ),
    ] {
        assert_eq!(codes("/items/{id}", "delete", status), expected, "{status}");
    }
    let delete = &document["paths"]["/items/{id}"]["delete"]["responses"];
    assert_eq!(delete["403"]["description"], "Not your item");
    assert_eq!(
        delete["409"]["description"],
        "`item_in_use`: Other items depend on it; `item_locked`: The item is locked"
    );
    assert_eq!(
        codes("/items", "get", "400"),
        ["invalid_cursor", "invalid_query"]
    );
    assert_eq!(codes("/items", "get", "422"), ["validation_error"]);
    assert_eq!(
        codes("/items", "get", "503"),
        ["request_timeout", "service_unavailable"]
    );
}

#[test]
#[should_panic(expected = "documents `409` without its codes")]
fn a_conflict_without_its_codes_panics() {
    let _ = OpenApiRouter::<()>::new().routes(wx_api::routes!(coded::undeclared));
}
