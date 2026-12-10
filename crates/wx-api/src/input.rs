//! DTOs and input normalization reusable across modules.
//! Normalization runs on deserialization, before validation.

use serde::{Deserialize, Deserializer};
use utoipa::IntoParams;
use uuid::Uuid;
use validator::Validate;

/// `{id}` path parameter; extract it with [`ValidatedPath`](crate::http::ValidatedPath).
///
/// Only for routes whose single path parameter is `{id}`: any other parameter is rejected, as
/// in every input. With the `mcp` feature it is also the input of a tool that takes an id.
#[derive(Debug, Deserialize, IntoParams, Validate)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
#[into_params(parameter_in = Path)]
#[serde(deny_unknown_fields)]
pub struct IdRequest {
    /// UUID ID of the resource.
    #[param(value_type = Uuid, format = Uuid)]
    pub id: Uuid,
}

/// Removes outer Unicode whitespace without modifying the inner content.
///
/// Usage on a `String` field of a DTO:
/// `#[serde(deserialize_with = "crate::input::trim")]`.
/// It does not validate whether the result is empty: that is up to `validator`.
pub fn trim<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let value = String::deserialize(deserializer)?;
    Ok(value.trim().to_owned())
}

/// Trims optional strings and converts whitespace-only values to `None`.
///
/// For optional filters, where a blank value means "no filter". For a field that changes a
/// value (`PATCH`), use [`trim_some`]: there `None` means "keep the value", and a blank value
/// must be rejected rather than ignored.
pub fn trim_optional<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<String>::deserialize(deserializer)?;
    Ok(value.and_then(|value| {
        let trimmed = value.trim().to_owned();
        (!trimmed.is_empty()).then_some(trimmed)
    }))
}

/// Trims the string of a change and keeps a whitespace-only value as `Some("")`, so its
/// `validator` rules (`length(min = 1)`) reject it.
///
/// For the optional string fields of a change (`PATCH`): a missing field is `None` and keeps the
/// current value; `null` and `"  "` are invalid values, not a silent "no change". Use it with
/// `#[serde(default, deserialize_with = "wx_api::input::trim_some")]`; `#[wx_api::dto]` then
/// documents the field as optional and not nullable. Non-string fields use [`non_null`].
pub fn trim_some<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = String::deserialize(deserializer)?;
    Ok(Some(value.trim().to_owned()))
}

/// A field of a change (`PATCH`) that may be left out but is never `null`.
///
/// A missing field is `None` and keeps the current value; `null` is rejected, because a client
/// that sends it expects the value to be cleared. Use it with
/// `#[serde(default, deserialize_with = "wx_api::input::non_null")]`; `#[wx_api::dto]` then
/// documents the field as optional and not nullable. For strings, [`trim_some`] also trims.
pub fn non_null<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

/// Trims text that may span several lines and turns its line breaks (`\r\n`, `\r`) into `\n`,
/// so every client stores and shows the same text.
///
/// For a multi-line `String` field (a `<textarea>`), next to [`multiline_text`]:
/// `#[serde(deserialize_with = "wx_api::input::trim_multiline")]`. The field of a change
/// (`PATCH`) uses [`trim_multiline_some`].
pub fn trim_multiline<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let value = String::deserialize(deserializer)?;
    Ok(normalize_lines(&value))
}

/// [`trim_multiline`] for the field of a change (`PATCH`), with the rules of [`trim_some`]: a
/// missing field is `None`, `null` is rejected and a blank value is kept as `Some("")`.
pub fn trim_multiline_some<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = String::deserialize(deserializer)?;
    Ok(Some(normalize_lines(&value)))
}

fn normalize_lines(value: &str) -> String {
    value
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim()
        .to_owned()
}

/// Validates text that may span several lines: line feeds (`\n`) are allowed, and any other
/// control character, tabs and carriage returns included, is rejected with the code
/// `non_control_character`, the one of `validator`'s rule for a single line.
///
/// Use it with `#[validate(custom(function = "wx_api::input::multiline_text"))]` (also on an
/// `Option<String>`) and read the field with [`trim_multiline`] or [`trim_multiline_some`], which
/// turn `\r\n` and `\r` into `\n`. OpenAPI cannot express it, so say in the field's doc comment
/// that line breaks are allowed.
pub fn multiline_text(value: &str) -> Result<(), validator::ValidationError> {
    if value
        .chars()
        .any(|character| character.is_control() && character != '\n')
    {
        let mut error = validator::ValidationError::new("non_control_character");
        error.message = Some("line breaks are allowed, other control characters are not".into());
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[derive(Deserialize)]
    struct Request {
        #[serde(deserialize_with = "trim")]
        value: String,
    }

    #[derive(Deserialize)]
    struct OptionalRequest {
        #[serde(default, deserialize_with = "trim_optional")]
        value: Option<String>,
    }

    #[test]
    fn trims_outer_whitespace_and_preserves_inner_content() {
        for (input, expected) in [
            (" Ana García ", "Ana García"),
            ("\t\nAna  García\r\n", "Ana  García"),
            ("\u{2003}Álvaro\u{00a0}", "Álvaro"),
            ("Ana", "Ana"),
            (" \t\n", ""),
            ("", ""),
        ] {
            let request: Request = serde_json::from_value(json!({"value": input})).unwrap();
            assert_eq!(request.value, expected);
        }
    }

    #[test]
    fn rejects_missing_null_and_non_string_values() {
        for input in [json!({}), json!({"value": null}), json!({"value": 42})] {
            assert!(serde_json::from_value::<Request>(input).is_err());
        }
    }

    #[test]
    fn trims_optional_strings_and_normalizes_blank_to_none() {
        for (input, expected) in [
            (json!({"value": " Ana García "}), Some("Ana García")),
            (json!({"value": " \t\n "}), None),
            (json!({"value": null}), None),
            (json!({}), None),
            (json!({"value": "A  B"}), Some("A  B")),
        ] {
            let request: OptionalRequest = serde_json::from_value(input).unwrap();
            assert_eq!(request.value.as_deref(), expected);
        }
    }

    #[derive(Deserialize)]
    struct ChangeRequest {
        #[serde(default, deserialize_with = "trim_some")]
        value: Option<String>,
    }

    #[test]
    fn trims_changes_and_keeps_blank_values_for_validation() {
        for (input, expected) in [
            (json!({"value": " Ana García "}), Some("Ana García")),
            (json!({"value": " \t\n "}), Some("")),
            (json!({}), None),
        ] {
            let request: ChangeRequest = serde_json::from_value(input).unwrap();
            assert_eq!(request.value.as_deref(), expected);
        }
        for input in [json!({"value": null}), json!({"value": 42})] {
            assert!(serde_json::from_value::<ChangeRequest>(input).is_err());
        }
    }

    #[derive(Deserialize)]
    struct NumberChange {
        #[serde(default, deserialize_with = "non_null")]
        value: Option<u32>,
    }

    #[test]
    fn changes_may_be_left_out_but_not_null() {
        let request: NumberChange = serde_json::from_value(json!({"value": 3})).unwrap();
        assert_eq!(request.value, Some(3));
        let request: NumberChange = serde_json::from_value(json!({})).unwrap();
        assert_eq!(request.value, None);
        assert!(serde_json::from_value::<NumberChange>(json!({"value": null})).is_err());
    }

    #[derive(Deserialize, Validate)]
    struct TextRequest {
        #[serde(deserialize_with = "trim_multiline")]
        #[validate(custom(function = "multiline_text"))]
        text: String,
        #[serde(default, deserialize_with = "trim_multiline_some")]
        #[validate(custom(function = "multiline_text"))]
        change: Option<String>,
    }

    #[test]
    fn multiline_text_is_trimmed_with_its_line_breaks_as_line_feeds() {
        for (input, expected) in [
            (" First\r\nsecond\rthird\n ", "First\nsecond\nthird"),
            ("\r\n\n Ana  García \n", "Ana  García"),
            ("Ana", "Ana"),
        ] {
            let request: TextRequest =
                serde_json::from_value(json!({"text": input, "change": input})).unwrap();
            assert_eq!(request.text, expected);
            assert_eq!(request.change.as_deref(), Some(expected));
            assert!(request.validate().is_ok(), "{input:?}");
        }
        let request: TextRequest = serde_json::from_value(json!({"text": "Ana"})).unwrap();
        assert_eq!(request.change, None);
        assert!(
            serde_json::from_value::<TextRequest>(json!({"text": "Ana", "change": null})).is_err()
        );
    }

    #[test]
    fn multiline_text_rejects_other_control_characters() {
        for text in [
            "tab\tseparated",
            "bell\u{7}",
            "nul\u{0}",
            "escape\u{1b}[31m",
            "next\u{85}line",
        ] {
            let request: TextRequest = serde_json::from_value(json!({"text": text})).unwrap();
            let errors = request.validate().unwrap_err();
            assert_eq!(
                errors.field_errors()["text"][0].code,
                "non_control_character",
                "{text:?}"
            );
            let request: TextRequest =
                serde_json::from_value(json!({"text": "valid", "change": text})).unwrap();
            assert!(
                request
                    .validate()
                    .unwrap_err()
                    .field_errors()
                    .contains_key("change")
            );
        }
        assert!(multiline_text("carriage\rreturn").is_err());
    }

    #[test]
    fn id_requests_accept_only_the_id() {
        let id = uuid::Uuid::from_u128(7);
        let request: IdRequest = serde_json::from_value(json!({ "id": id })).unwrap();
        assert_eq!(request.id, id);
        assert!(serde_json::from_value::<IdRequest>(json!({ "id": id, "owner_id": id })).is_err());
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn id_requests_are_closed_objects_in_json_schema() {
        let schema = serde_json::to_value(schemars::schema_for!(IdRequest)).unwrap();
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema["required"], json!(["id"]));
        assert_eq!(schema["properties"]["id"]["format"], "uuid");
    }
}
