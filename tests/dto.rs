//! `#[wx_api::dto]`: the rules declared in `#[validate]` and `#[serde(default)]` are the ones
//! the OpenAPI document shows.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::{IntoParams, OpenApi, ToSchema};
use validator::Validate;
use wx_api::axum::http::StatusCode;

#[derive(Debug, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
enum Sort {
    #[default]
    CreatedAt,
    Name,
}

fn default_limit() -> u16 {
    20
}

#[wx_api::dto]
#[derive(Deserialize, ToSchema, Validate)]
struct CreateRequest {
    /// Free text without control characters.
    #[validate(length(min = 1, max = 100), non_control_character)]
    #[schema(example = "Keyboard")]
    name: String,
    #[validate(length(max = 3))]
    tags: Option<Vec<String>>,
    #[validate(range(exclusive_min = 0.0, max = 5.0))]
    rating: f32,
    #[validate(email)]
    contact: Option<String>,
}

#[wx_api::dto]
#[derive(Deserialize, IntoParams, Validate)]
#[into_params(parameter_in = Query)]
struct ListRequest {
    #[serde(default = "default_limit")]
    #[validate(range(min = 1, max = 100))]
    limit: u16,
    #[serde(default)]
    #[param(inline)]
    sort: Sort,
    #[validate(length(equal = 26))]
    after: Option<String>,
}

#[utoipa::path(
    post,
    path = "/items",
    params(ListRequest),
    request_body = CreateRequest,
    responses((status = 204))
)]
#[allow(dead_code)]
async fn create() -> StatusCode {
    StatusCode::NO_CONTENT
}

/// A change (`PATCH`): each field may be left out, never `null`.
#[wx_api::dto]
#[derive(Debug, Deserialize, ToSchema, Validate)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct UpdateRequest {
    #[serde(default, deserialize_with = "wx_api::input::trim_some")]
    #[validate(length(min = 1, max = 100))]
    name: Option<String>,
    #[serde(default, deserialize_with = "wx_api::input::non_null")]
    #[validate(range(max = 1000))]
    stock: Option<u32>,
    /// Optional in a creation, where `null` means "none".
    #[serde(default)]
    note: Option<String>,
}

#[derive(OpenApi)]
#[openapi(paths(create), components(schemas(UpdateRequest)))]
struct Documentation;

fn document() -> Value {
    serde_json::to_value(Documentation::openapi()).unwrap()
}

#[test]
fn body_constraints_come_from_validate() {
    let document = document();
    let properties = &document["components"]["schemas"]["CreateRequest"]["properties"];
    assert_eq!(properties["name"]["minLength"], 1);
    assert_eq!(properties["name"]["maxLength"], 100);
    // Items written by hand stay next to the derived ones.
    assert_eq!(properties["name"]["example"], "Keyboard");
    assert_eq!(properties["tags"]["maxItems"], 3);
    assert_eq!(properties["rating"]["exclusiveMinimum"], 0.0);
    assert_eq!(properties["rating"]["maximum"], 5.0);
    assert_eq!(properties["contact"]["format"], "email");
}

#[test]
fn parameter_constraints_and_defaults_come_from_validate_and_serde() {
    let document = document();
    let parameters = document["paths"]["/items"]["post"]["parameters"]
        .as_array()
        .unwrap();
    let schema = |name: &str| {
        parameters
            .iter()
            .find(|parameter| parameter["name"] == name)
            .unwrap_or_else(|| panic!("missing {name}"))["schema"]
            .clone()
    };
    let limit = schema("limit");
    assert_eq!(limit["minimum"], 1);
    assert_eq!(limit["maximum"], 100);
    assert_eq!(limit["default"], json!(default_limit()));
    // The default is the serialized `Default` value, not a string written by hand. utoipa
    // places it next to an inlined enum with `allOf`; the served document merges them
    // (`Application`, decision 0014).
    assert_eq!(schema("sort")["allOf"][1]["default"], "created_at");
    let after = schema("after");
    assert_eq!(after["minLength"], 26);
    assert_eq!(after["maxLength"], 26);
}

#[test]
fn changes_are_optional_and_not_nullable() {
    let document = document();
    let schema = &document["components"]["schemas"]["UpdateRequest"];
    assert_eq!(schema.get("required"), None, "{schema:#}");
    let properties = &schema["properties"];
    assert_eq!(
        properties["name"],
        json!({ "type": "string", "minLength": 1, "maxLength": 100 })
    );
    assert_eq!(properties["stock"]["type"], "integer");
    assert_eq!(properties["stock"]["maximum"], 1000);
    assert_eq!(properties["note"]["type"], json!(["string", "null"]));

    let change: UpdateRequest = serde_json::from_value(json!({ "name": " Mouse " })).unwrap();
    assert_eq!(
        (change.name.as_deref(), change.stock),
        (Some("Mouse"), None)
    );
    for body in [json!({ "name": null }), json!({ "stock": null })] {
        assert!(
            serde_json::from_value::<UpdateRequest>(body.clone()).is_err(),
            "{body}"
        );
    }
    let _ = change.note;
}

/// MCP tools see the same change: optional, not nullable, with its rules.
#[cfg(feature = "mcp")]
#[test]
fn changes_are_not_nullable_in_json_schema() {
    let schema = serde_json::to_value(schemars::schema_for!(UpdateRequest)).unwrap();
    assert_eq!(schema.get("required"), None, "{schema:#}");
    let properties = &schema["properties"];
    assert_eq!(
        properties["name"],
        json!({ "type": "string", "minLength": 1, "maxLength": 100 })
    );
    assert_eq!(properties["stock"]["type"], "integer");
    assert_eq!(properties["stock"]["maximum"], 1000);
    assert_eq!(properties["note"]["type"], json!(["string", "null"]));
}

#[test]
fn the_documented_rules_are_the_enforced_ones() {
    let valid: CreateRequest =
        serde_json::from_value(json!({ "name": "Keyboard", "rating": 5.0 })).unwrap();
    assert!(valid.validate().is_ok());
    let invalid: CreateRequest = serde_json::from_value(
        json!({ "name": "", "rating": 0.0, "tags": ["a", "b", "c", "d"], "contact": "no" }),
    )
    .unwrap();
    let errors = invalid.validate().unwrap_err();
    let fields = errors.field_errors();
    for field in ["name", "rating", "tags", "contact"] {
        assert!(fields.contains_key(field), "{field}");
    }

    let defaults: ListRequest = serde_json::from_value(json!({})).unwrap();
    assert_eq!(defaults.limit, default_limit());
    assert!(matches!(defaults.sort, Sort::CreatedAt));
    let _ = (defaults.after, Sort::Name);
}
