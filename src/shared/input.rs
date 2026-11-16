//! DTO y normalización de entrada reutilizables entre módulos.
//! La normalización se ejecuta al deserializar, antes de validar.

use serde::{Deserialize, Deserializer};
use utoipa::IntoParams;
use uuid::Uuid;

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct IdRequest {
    /// ID UUID del recurso.
    #[param(value_type = Uuid, format = Uuid)]
    pub id: Uuid,
}

/// Elimina espacios Unicode exteriores sin modificar el contenido interior.
///
/// Uso en un campo `String` de un DTO:
/// `#[serde(deserialize_with = "crate::shared::input::trim")]`.
/// No valida si el resultado está vacío: eso corresponde a `validator`.
pub fn trim<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let value = String::deserialize(deserializer)?;
    Ok(value.trim().to_owned())
}

/// Trims optional strings and converts whitespace-only values to `None`.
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
}
