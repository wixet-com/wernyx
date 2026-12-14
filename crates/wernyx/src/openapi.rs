//! What the service announces about itself, and the final touches of its OpenAPI document.

use serde_json::{Map, Value};
use utoipa::openapi::{InfoBuilder, OpenApi};

/// Name, version and description of the service: the OpenAPI `info` and, with
/// [`Application::with_mcp`](crate::Application::with_mcp), the MCP `serverInfo`.
///
/// [`service_info!`](crate::service_info) takes them from the application's `Cargo.toml`, so
/// they are declared once. Build it by hand only to announce a different name.
///
/// ```
/// let info = wernyx::ServiceInfo::new("Notes API", "1.4.0").description("Personal notes.");
/// assert_eq!(info.name(), "Notes API");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceInfo {
    name: String,
    version: String,
    description: Option<String>,
}

impl ServiceInfo {
    pub fn new(name: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            version: version.into(),
            description: None,
        }
    }

    /// Description for clients and agents; an empty one is left out.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        let description = description.into();
        self.description = (!description.trim().is_empty()).then_some(description);
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    /// Replaces the whole `info`: nothing is kept from the one the router brought (with
    /// `utoipa-axum`, its own name, version and author).
    pub(crate) fn apply(&self, openapi: &mut OpenApi) {
        openapi.info = InfoBuilder::new()
            .title(self.name.clone())
            .version(self.version.clone())
            .description(self.description.clone())
            .build();
    }
}

/// The [`ServiceInfo`] of the crate that calls it: `name`, `version` and `description` of its
/// `Cargo.toml`.
///
/// ```
/// let info = wernyx::service_info!();
/// assert_eq!(info.name(), env!("CARGO_PKG_NAME"));
/// assert_eq!(info.version(), env!("CARGO_PKG_VERSION"));
/// ```
#[macro_export]
macro_rules! service_info {
    () => {
        $crate::ServiceInfo::new(
            ::core::env!("CARGO_PKG_NAME"),
            ::core::env!("CARGO_PKG_VERSION"),
        )
        .description(::core::env!("CARGO_PKG_DESCRIPTION"))
    };
}

/// The served document, with two compositions of `utoipa` fixed for client generators.
///
/// - A generic type such as `CursorPage<Product>` gets a copy of `Product` instead of a
///   `$ref` to it, and generators emit a second type for the same model
///   (`CursorPageProductItemsItem`). A copy identical to a component becomes a `$ref` to it.
/// - For a field with `#[serde(default)]` (or a title, description, `readOnly`, `writeOnly`)
///   whose type is another schema, `utoipa` emits `allOf: [<type>, {"type": "object",
///   "default": …}]`: a value that is a string and an object at once, which client generators
///   reject. The annotations go into the inline schema (`{"type": "string", "enum": […],
///   "default": "id"}`) or, after a `$ref`, stay in an `allOf` item without `type`.
pub(crate) fn served_document(openapi: &OpenApi) -> Value {
    let mut document = serde_json::to_value(openapi).expect("an OpenAPI document is valid JSON");
    merge_annotations(&mut document);
    reference_components(&mut document);
    document
}

/// Replaces the copies of a component schema with a `$ref` to it.
///
/// Only schemas that define a model (with `properties`, `enum` or `oneOf`) are matched: a
/// plain `{"type": "string"}` is not a copy of a component that happens to be a string. Two
/// identical components are ambiguous, and their copies are left alone.
fn reference_components(document: &mut Value) {
    let Some(Value::Object(schemas)) = document.pointer("/components/schemas").cloned() else {
        return;
    };
    let mut models: Vec<(String, Value)> = Vec::new();
    let mut ambiguous = Vec::new();
    for (name, schema) in schemas {
        if !is_model(&schema) {
            continue;
        }
        if let Some((other, _)) = models.iter().find(|(_, model)| *model == schema) {
            ambiguous.push(other.clone());
            ambiguous.push(name);
        } else {
            models.push((name, schema));
        }
    }
    models.retain(|(name, _)| !ambiguous.contains(name));
    if models.is_empty() {
        return;
    }
    let Value::Object(root) = document else {
        return;
    };
    for (key, value) in root.iter_mut() {
        if key != "components" {
            reference_copies(value, &models);
            continue;
        }
        let Value::Object(components) = value else {
            continue;
        };
        for (kind, entries) in components.iter_mut() {
            match (kind.as_str(), entries) {
                // A component is not a copy of itself: only what it contains is matched.
                ("schemas", Value::Object(schemas)) => schemas
                    .values_mut()
                    .for_each(|schema| reference_nested_copies(schema, &models)),
                (_, entries) => reference_copies(entries, &models),
            }
        }
    }
}

fn is_model(schema: &Value) -> bool {
    schema.as_object().is_some_and(|schema| {
        ["properties", "enum", "oneOf"]
            .iter()
            .any(|key| schema.contains_key(*key))
    })
}

fn reference_copies(value: &mut Value, models: &[(String, Value)]) {
    if let Some((name, _)) = models.iter().find(|(_, model)| model == value) {
        *value = serde_json::json!({ "$ref": format!("#/components/schemas/{name}") });
        return;
    }
    reference_nested_copies(value, models);
}

fn reference_nested_copies(value: &mut Value, models: &[(String, Value)]) {
    match value {
        Value::Object(object) => object
            .values_mut()
            .for_each(|value| reference_copies(value, models)),
        Value::Array(items) => items
            .iter_mut()
            .for_each(|value| reference_copies(value, models)),
        _ => {}
    }
}

const ANNOTATIONS: &[&str] = &["title", "description", "default", "readOnly", "writeOnly"];

fn merge_annotations(value: &mut Value) {
    match value {
        Value::Object(object) => {
            object.values_mut().for_each(merge_annotations);
            if let Some(merged) = merged_all_of(object) {
                *value = merged;
            }
        }
        Value::Array(items) => items.iter_mut().for_each(merge_annotations),
        _ => {}
    }
}

/// The schema that replaces `object`, if it is `utoipa`'s composition of a type and its
/// annotations; otherwise the annotation item, if any, loses its `type`.
fn merged_all_of(object: &mut Map<String, Value>) -> Option<Value> {
    let Some(Value::Array(items)) = object.get_mut("allOf") else {
        return None;
    };
    let [schema, annotations] = items.as_mut_slice() else {
        return None;
    };
    if !is_annotation_item(annotations) {
        return None;
    }
    let inline = schema
        .as_object()
        .is_some_and(|schema| schema.contains_key("type") && !schema.contains_key("$ref"));
    let annotations = annotations.as_object_mut().expect("checked above");
    annotations.remove("type");
    if !inline || object.len() != 1 {
        return None;
    }
    let Some(Value::Array(mut items)) = object.remove("allOf") else {
        unreachable!("checked above")
    };
    let Value::Object(annotations) = items.pop().expect("two items") else {
        unreachable!("checked above")
    };
    let mut schema = items.pop().expect("two items");
    let target = schema.as_object_mut().expect("checked above");
    for (key, value) in annotations {
        target.entry(key).or_insert(value);
    }
    Some(schema)
}

/// `{"type": "object"}` with only annotations: what `utoipa` adds, not a real object schema.
fn is_annotation_item(item: &Value) -> bool {
    item.as_object().is_some_and(|item| {
        item.get("type") == Some(&Value::from("object"))
            && item.len() > 1
            && item
                .keys()
                .all(|key| key == "type" || ANNOTATIONS.contains(&key.as_str()))
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn merged(mut value: Value) -> Value {
        merge_annotations(&mut value);
        value
    }

    #[test]
    fn an_inline_type_takes_its_default() {
        let schema = json!({ "allOf": [
            { "type": "string", "enum": ["id", "name"] },
            { "type": "object", "default": "id" },
        ]});
        assert_eq!(
            merged(schema),
            json!({ "type": "string", "enum": ["id", "name"], "default": "id" })
        );
    }

    #[test]
    fn a_reference_keeps_the_composition_without_the_object_type() {
        let schema = json!({ "allOf": [
            { "$ref": "#/components/schemas/Sort" },
            { "type": "object", "default": "id", "description": "Field to sort by." },
        ]});
        assert_eq!(
            merged(schema),
            json!({ "allOf": [
                { "$ref": "#/components/schemas/Sort" },
                { "default": "id", "description": "Field to sort by." },
            ]})
        );
    }

    #[test]
    fn the_inline_type_keeps_its_own_annotations_and_nested_schemas_are_fixed() {
        let schema = json!({ "properties": { "sort": { "allOf": [
            { "type": "string", "description": "Own." },
            { "type": "object", "description": "Field's.", "default": "id" },
        ]}}});
        assert_eq!(
            merged(schema),
            json!({ "properties": { "sort":
                { "type": "string", "description": "Own.", "default": "id" }
            }})
        );
    }

    #[test]
    fn real_compositions_are_left_alone() {
        let schemas = [
            json!({ "allOf": [
                { "$ref": "#/components/schemas/Base" },
                { "type": "object", "properties": { "extra": { "type": "string" } } },
            ]}),
            json!({ "allOf": [{ "type": "string" }, { "type": "object" }] }),
            json!({ "allOf": [{ "type": "string" }, { "minLength": 1 }, { "type": "object", "default": "x" }] }),
        ];
        for schema in schemas {
            assert_eq!(merged(schema.clone()), schema);
        }
    }

    fn served(document: Value) -> Value {
        let openapi: OpenApi = serde_json::from_value(document).unwrap();
        served_document(&openapi)
    }

    fn document(schemas: Value, response: Value) -> Value {
        json!({
            "openapi": "3.1.0",
            "info": { "title": "test", "version": "1" },
            "paths": { "/items": { "get": { "responses": { "200": {
                "description": "",
                "content": { "application/json": { "schema": response } },
            }}}}},
            "components": { "schemas": schemas },
        })
    }

    #[test]
    fn copies_of_a_component_become_references() {
        let product = json!({
            "type": "object",
            "properties": { "id": { "type": "string" } },
            "required": ["id"],
        });
        let page = json!({
            "type": "object",
            "properties": { "items": { "type": "array", "items": product } },
        });
        let served = served(document(
            json!({ "Product": product, "CursorPage_Product": page }),
            json!({ "type": "array", "items": product }),
        ));
        let reference = json!({ "$ref": "#/components/schemas/Product" });
        assert_eq!(
            served["components"]["schemas"]["CursorPage_Product"]["properties"]["items"]["items"],
            reference
        );
        assert_eq!(
            served["paths"]["/items"]["get"]["responses"]["200"]["content"]["application/json"]["schema"]
                ["items"],
            reference
        );
        assert_eq!(served["components"]["schemas"]["Product"], product);
    }

    #[test]
    fn plain_and_ambiguous_schemas_are_not_references() {
        let model = json!({ "type": "object", "properties": { "id": { "type": "string" } } });
        let schemas = json!({
            "Email": { "type": "string" },
            "First": model,
            "Second": model,
            "Holder": { "type": "object", "properties": {
                "email": { "type": "string" },
                "model": model,
            }},
        });
        let served = served(document(schemas.clone(), json!({ "type": "string" })));
        assert_eq!(served["components"]["schemas"], schemas);
    }

    #[test]
    fn the_info_is_only_the_services() {
        let mut openapi = OpenApi::default();
        openapi.info.contact = Some(Default::default());
        ServiceInfo::new("notes", "1.2.0")
            .description("Notes.")
            .apply(&mut openapi);
        assert_eq!(
            serde_json::to_value(&openapi.info).unwrap(),
            json!({ "title": "notes", "version": "1.2.0", "description": "Notes." })
        );
        ServiceInfo::new("notes", "1")
            .description(" ")
            .apply(&mut openapi);
        assert_eq!(openapi.info.description, None);
    }
}
