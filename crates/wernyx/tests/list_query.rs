//! `pagination::ListQuery`: the standard page parameters plus the resource's filters, from
//! one query string or one JSON object, with the common error envelope, one OpenAPI
//! declaration and, with `mcp`, one JSON Schema.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tower::ServiceExt;
use utoipa::{IntoParams, OpenApi, ToSchema};
use validator::Validate;
use wernyx::{
    axum::{
        Json, Router,
        body::Body,
        http::{Request, StatusCode},
        routing::get,
    },
    http::ValidatedQuery,
    pagination::{ListQuery, NoFilters},
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
enum ProductSort {
    #[default]
    Id,
    Name,
}

#[wernyx::dto]
#[derive(Debug, Deserialize, IntoParams, Validate)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields)]
struct ProductFilters {
    #[validate(length(min = 3, max = 100))]
    name: Option<String>,
}

type ListProductsRequest = ListQuery<ProductSort, ProductFilters>;

#[utoipa::path(get, path = "/products", params(ListProductsRequest), responses((status = 200)))]
async fn list(ValidatedQuery(query): ValidatedQuery<ListProductsRequest>) -> Json<Value> {
    let ListQuery { page, filters, .. } = query;
    Json(json!({
        "limit": page.limit,
        "after": page.after,
        "sort": page.sort,
        "direction": page.direction,
        "name": filters.name,
    }))
}

async fn list_tags(ValidatedQuery(query): ValidatedQuery<ListQuery<ProductSort>>) -> Json<Value> {
    Json(json!({ "limit": query.page.limit }))
}

fn router() -> Router {
    Router::new()
        .route("/products", get(list))
        .route("/tags", get(list_tags))
}

async fn get_json(uri: &str) -> (StatusCode, Value) {
    let response = router()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = wernyx::axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

#[tokio::test]
async fn page_parameters_and_filters_come_from_one_query_string() {
    assert_eq!(
        get_json("/products").await,
        (
            StatusCode::OK,
            json!({ "limit": 20, "after": null, "sort": "id", "direction": "desc", "name": null })
        )
    );
    assert_eq!(
        get_json("/products?name=Key%20board&limit=5&sort=name&direction=asc&after=abc").await,
        (
            StatusCode::OK,
            json!({ "limit": 5, "after": "abc", "sort": "name", "direction": "asc", "name": "Key board" })
        )
    );
    assert_eq!(
        get_json("/tags?limit=7").await,
        (StatusCode::OK, json!({ "limit": 7 }))
    );
}

#[tokio::test]
async fn page_and_filter_rules_are_reported_together() {
    let (status, body) = get_json("/products?limit=0&after=&name=ab").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["code"], "validation_error");
    for field in ["limit", "after", "name"] {
        assert!(body["errors"][field].is_array(), "{field}: {body}");
    }
}

#[tokio::test]
async fn unknown_or_malformed_parameters_are_rejected() {
    for uri in [
        "/products?nmae=abc",
        "/products?limit=many",
        "/products?sort=price",
        "/products?limit=5&limit=6",
        "/tags?name=abc",
    ] {
        let (status, body) = get_json(uri).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}");
        assert_eq!(body["code"], "invalid_query", "{uri}");
    }
}

#[derive(OpenApi)]
#[openapi(paths(list))]
struct Documentation;

#[test]
fn the_document_lists_page_parameters_then_filters() {
    let document = serde_json::to_value(Documentation::openapi()).unwrap();
    let parameters = document["paths"]["/products"]["get"]["parameters"]
        .as_array()
        .unwrap()
        .clone();
    let names: Vec<&str> = parameters
        .iter()
        .map(|parameter| parameter["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["limit", "after", "sort", "direction", "name"]);
    let schema = |index: usize| parameters[index]["schema"].clone();
    assert_eq!(
        (
            schema(0)["minimum"].clone(),
            schema(0)["maximum"].clone(),
            schema(0)["default"].clone()
        ),
        (json!(1), json!(100), json!(20))
    );
    assert_eq!(schema(1)["maxLength"], 4096);
    assert_eq!(schema(2)["allOf"][1]["default"], "id");
    assert_eq!(schema(3)["allOf"][1]["default"], "desc");
    assert_eq!(schema(4)["minLength"], 3);
    assert!(
        parameters
            .iter()
            .all(|parameter| parameter["in"] == "query")
    );
    let _ = NoFilters::default();
}

/// What client generators read: `utoipa`'s `allOf` of the enum and an object with its default
/// becomes one schema, and the document announces the service, not `utoipa-axum`.
#[tokio::test]
async fn the_served_document_has_plain_defaults_and_the_service_info() {
    let application = wernyx::Application::new(
        wernyx::ServiceInfo::new("catalog", "2.1.0").description("Products."),
        router(),
        Documentation::openapi(),
    );
    let response = application
        .into_router()
        .oneshot(
            Request::builder()
                .uri("/openapi.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = wernyx::axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let document: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        document["info"],
        json!({ "title": "catalog", "version": "2.1.0", "description": "Products." })
    );
    let parameters = &document["paths"]["/products"]["get"]["parameters"];
    assert_eq!(
        parameters[2]["schema"],
        json!({ "type": "string", "enum": ["id", "name"], "default": "id" })
    );
    assert_eq!(
        parameters[3]["schema"],
        json!({ "type": "string", "enum": ["asc", "desc"], "default": "desc" })
    );
    assert!(
        !body
            .windows(b"allOf".len())
            .any(|window| window == b"allOf"),
        "{document:#}"
    );
}

#[test]
fn json_objects_follow_the_same_rules_as_query_strings() {
    let from_json = |value: Value| serde_json::from_value::<ListProductsRequest>(value);
    let from_query = |query: &str| serde_urlencoded::from_str::<ListProductsRequest>(query);

    let json =
        from_json(json!({ "limit": 5, "sort": "name", "after": null, "name": "abc" })).unwrap();
    let query = from_query("limit=5&sort=name&name=abc").unwrap();
    for request in [&json, &query] {
        assert_eq!(request.page.limit, 5);
        assert_eq!(request.page.sort, ProductSort::Name);
        assert_eq!(request.page.after, None);
        assert_eq!(request.filters.name.as_deref(), Some("abc"));
    }
    // Defaults, in any order of the parameters.
    let defaults = from_json(json!({ "name": "abc" })).unwrap();
    assert_eq!(defaults.page.limit, 20);
    assert_eq!(defaults.page.sort, ProductSort::Id);

    // Each format keeps its own types: JSON does not read numbers from strings.
    assert!(from_json(json!({ "limit": "5" })).is_err());
    assert!(from_query("limit=five").is_err());
    // Unknown and repeated parameters are rejected in both.
    assert!(from_json(json!({ "owner_id": "x" })).is_err());
    assert!(from_query("limit=5&limit=6").is_err());
    assert!(serde_json::from_str::<ListProductsRequest>(r#"{"limit": 5, "limit": 6}"#).is_err());
    assert!(serde_json::from_value::<ListQuery<ProductSort>>(json!({ "name": "abc" })).is_err());
    // Validation is the same `Validate`.
    assert!(
        from_json(json!({ "limit": 0 }))
            .unwrap()
            .validate()
            .is_err()
    );
}

#[cfg(feature = "mcp")]
#[test]
fn json_schema_lists_the_page_and_filter_properties() {
    let schema = serde_json::to_value(schemars::schema_for!(ListProductsRequest)).unwrap();
    let properties = schema["properties"].as_object().unwrap();
    let mut names: Vec<_> = properties.keys().map(String::as_str).collect();
    names.sort_unstable();
    assert_eq!(names, ["after", "direction", "limit", "name", "sort"]);
    assert_eq!(properties["limit"]["minimum"], 1);
    assert_eq!(properties["limit"]["maximum"], 100);
    assert_eq!(properties["limit"]["default"], 20);
    assert_eq!(properties["name"]["minLength"], 3);
    assert_eq!(schema["additionalProperties"], false);
    assert!(
        schema
            .get("required")
            .is_none_or(|required| required == &json!([]))
    );
}
