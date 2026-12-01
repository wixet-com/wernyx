//! Secure, resource-bound keyset pagination primitives.

use std::fmt;

use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::Sha256;
use utoipa::ToSchema;

use crate::error::ConfigError;

const MAX_CURSOR_LENGTH: usize = 4096;
const CURSOR_VERSION: u8 = 1;
/// Separa estas firmas de cualquier otro uso de la misma clave. Es fija y neutral: cada
/// aplicación ya tiene su `CURSOR_HMAC_KEY`. Cambiarla invalida todos los cursores emitidos.
const SIGNING_DOMAIN: &[u8] = b"wx-api.pagination.cursor.v1.";

pub const DEFAULT_PAGE_LIMIT: u16 = 20;

/// Filas que la búsqueda híbrida recorre en orden antes de pasar al índice de trigramas
/// (`:scan_budget` en la plantilla de `guides::pagination`). Fijo para todas las consultas:
/// acota el peor caso a unos 25 ms con un millón de filas.
pub const SEARCH_SCAN_BUDGET: i64 = 10_000;

#[derive(Debug)]
#[non_exhaustive]
pub enum PaginationError {
    InvalidCursor,
    Internal(anyhow::Error),
}

impl From<anyhow::Error> for PaginationError {
    fn from(error: anyhow::Error) -> Self {
        Self::Internal(error)
    }
}

impl fmt::Display for PaginationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCursor => formatter.write_str("invalid pagination cursor"),
            Self::Internal(error) => write!(formatter, "pagination operation failed: {error}"),
        }
    }
}

impl std::error::Error for PaginationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Internal(error) => Some(error.as_ref()),
            Self::InvalidCursor => None,
        }
    }
}

pub fn default_page_limit() -> u16 {
    DEFAULT_PAGE_LIMIT
}

/// Página de un listado. La construye [`PageQuery`]; puede ganar campos sin romper la API.
#[derive(Debug, Serialize, ToSchema)]
#[non_exhaustive]
pub struct CursorPage<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SortDirection {
    Asc,
    #[default]
    Desc,
}

/// Entity-specific data needed to encode and validate a keyset cursor.
pub trait PaginationSpec: fmt::Debug + Clone {
    type Row;
    type Sort: fmt::Debug + Clone + PartialEq + Serialize + DeserializeOwned;
    type Filters: fmt::Debug + Clone + PartialEq + Serialize + DeserializeOwned;
    type Position: fmt::Debug + Clone + Serialize + DeserializeOwned;

    const RESOURCE: &'static str;

    fn position(row: &Self::Row, sort: &Self::Sort) -> Self::Position;
    fn position_matches(position: &Self::Position, sort: &Self::Sort) -> bool;
}

/// HMAC-SHA256 signing key. Its debug representation never reveals key material.
#[derive(Clone)]
pub struct CursorSigner([u8; 32]);

impl fmt::Debug for CursorSigner {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("CursorSigner([REDACTED])")
    }
}

impl CursorSigner {
    pub fn from_key(key: [u8; 32]) -> Self {
        Self(key)
    }

    /// Clave de `CURSOR_HMAC_KEY`; el error ([`ConfigError::setting`] = `CURSOR_HMAC_KEY`)
    /// no incluye el valor.
    pub fn from_base64(encoded: &str) -> Result<Self, ConfigError> {
        // No incluir el valor ni los errores del decodificador en mensajes de arranque.
        let invalid = |message: &'static str| ConfigError::of("CURSOR_HMAC_KEY", message);
        if encoded.len() != 44 {
            return Err(invalid(
                "CURSOR_HMAC_KEY debe codificar exactamente 32 bytes en Base64 estándar",
            ));
        }
        let decoded = STANDARD
            .decode(encoded)
            .map_err(|_| invalid("CURSOR_HMAC_KEY no es Base64 estándar válido"))?;
        let key: [u8; 32] = decoded
            .try_into()
            .map_err(|_| invalid("CURSOR_HMAC_KEY debe codificar exactamente 32 bytes"))?;
        Ok(Self::from_key(key))
    }

    #[cfg(test)]
    pub(crate) fn key(&self) -> &[u8; 32] {
        &self.0
    }
}

/// Request parameters bound to a signed cursor, except for the mutable page size.
#[derive(Debug, Clone)]
pub struct PageQuery<P: PaginationSpec> {
    pub limit: u16,
    pub sort: P::Sort,
    pub direction: SortDirection,
    pub filters: P::Filters,
    pub after: Option<P::Position>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CursorEnvelope<S, F, P> {
    version: u8,
    resource: String,
    sort: S,
    direction: SortDirection,
    filters: F,
    position: P,
}

impl<P: PaginationSpec> PageQuery<P> {
    pub fn new(
        limit: u16,
        sort: P::Sort,
        direction: SortDirection,
        filters: P::Filters,
        after: Option<&str>,
        signer: &CursorSigner,
    ) -> Result<Self, PaginationError> {
        if !(1..=100).contains(&limit) {
            return Err(PaginationError::InvalidCursor);
        }
        let after = after
            .map(|token| decode_cursor::<P>(token, &sort, direction, &filters, signer))
            .transpose()?;
        Ok(Self {
            limit,
            sort,
            direction,
            filters,
            after,
        })
    }

    pub fn fetch_limit(&self) -> i64 {
        i64::from(self.limit) + 1
    }

    pub fn into_page(
        self,
        mut rows: Vec<P::Row>,
        signer: &CursorSigner,
    ) -> Result<CursorPage<P::Row>, PaginationError> {
        let has_more = rows.len() > usize::from(self.limit);
        if has_more {
            rows.truncate(usize::from(self.limit));
        }
        let next_cursor = if has_more {
            rows.last()
                .map(|row| {
                    let position = P::position(row, &self.sort);
                    encode_cursor::<P>(self.sort, self.direction, self.filters, position, signer)
                })
                .transpose()?
        } else {
            None
        };
        Ok(CursorPage {
            items: rows,
            next_cursor,
            has_more,
        })
    }
}

fn encode_cursor<P: PaginationSpec>(
    sort: P::Sort,
    direction: SortDirection,
    filters: P::Filters,
    position: P::Position,
    signer: &CursorSigner,
) -> anyhow::Result<String> {
    let envelope = CursorEnvelope {
        version: CURSOR_VERSION,
        resource: P::RESOURCE.to_owned(),
        sort,
        direction,
        filters,
        position,
    };
    let json = serde_json::to_vec(&envelope)?;
    let payload = URL_SAFE_NO_PAD.encode(json);
    let mut mac = Hmac::<Sha256>::new_from_slice(&signer.0)?;
    mac.update(SIGNING_DOMAIN);
    mac.update(payload.as_bytes());
    let signature = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
    let token = format!("v1.{payload}.{signature}");
    if token.len() > MAX_CURSOR_LENGTH {
        anyhow::bail!("generated pagination cursor exceeds maximum length");
    }
    Ok(token)
}

fn decode_cursor<P: PaginationSpec>(
    token: &str,
    sort: &P::Sort,
    direction: SortDirection,
    filters: &P::Filters,
    signer: &CursorSigner,
) -> Result<P::Position, PaginationError> {
    if token.len() > MAX_CURSOR_LENGTH {
        return Err(PaginationError::InvalidCursor);
    }
    let mut parts = token.split('.');
    let (Some(version), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(PaginationError::InvalidCursor);
    };
    if version != "v1" {
        return Err(PaginationError::InvalidCursor);
    }

    let signature = URL_SAFE_NO_PAD
        .decode(signature)
        .map_err(|_| PaginationError::InvalidCursor)?;
    let mut mac =
        Hmac::<Sha256>::new_from_slice(&signer.0).map_err(|_| PaginationError::InvalidCursor)?;
    mac.update(SIGNING_DOMAIN);
    mac.update(payload.as_bytes());
    mac.verify_slice(&signature)
        .map_err(|_| PaginationError::InvalidCursor)?;

    let json = URL_SAFE_NO_PAD
        .decode(payload)
        .map_err(|_| PaginationError::InvalidCursor)?;
    let envelope: CursorEnvelope<P::Sort, P::Filters, P::Position> =
        serde_json::from_slice(&json).map_err(|_| PaginationError::InvalidCursor)?;
    if envelope.version != CURSOR_VERSION
        || envelope.resource != P::RESOURCE
        || envelope.sort != *sort
        || envelope.direction != direction
        || envelope.filters != *filters
        || !P::position_matches(&envelope.position, sort)
    {
        return Err(PaginationError::InvalidCursor);
    }
    Ok(envelope.position)
}

#[cfg(test)]
mod tests {
    use serde::{Deserialize, Serialize};

    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    enum Sort {
        Name,
        Id,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct Filters {
        search: Option<String>,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Position {
        sort: Sort,
        value: String,
        id: u64,
    }

    #[derive(Debug, Clone)]
    struct Users;

    impl PaginationSpec for Users {
        type Row = Position;
        type Sort = Sort;
        type Filters = Filters;
        type Position = Position;
        const RESOURCE: &'static str = "users";

        fn position(row: &Position, sort: &Sort) -> Position {
            Position {
                sort: sort.clone(),
                value: row.value.clone(),
                id: row.id,
            }
        }
        fn position_matches(position: &Position, sort: &Sort) -> bool {
            &position.sort == sort
        }
    }

    #[derive(Debug, Clone)]
    struct Teams;

    impl PaginationSpec for Teams {
        type Row = Position;
        type Sort = Sort;
        type Filters = Filters;
        type Position = Position;
        const RESOURCE: &'static str = "teams";

        fn position(row: &Position, sort: &Sort) -> Position {
            Users::position(row, sort)
        }
        fn position_matches(position: &Position, sort: &Sort) -> bool {
            Users::position_matches(position, sort)
        }
    }

    fn signer(byte: u8) -> CursorSigner {
        CursorSigner::from_key([byte; 32])
    }

    #[test]
    fn pagination_error_preserves_internal_source_and_supports_anyhow_conversion() {
        let error = PaginationError::Internal(anyhow::anyhow!("cursor encoding failure"));
        assert!(error.to_string().contains("cursor encoding failure"));
        assert!(std::error::Error::source(&error).is_some());
        let anyhow_error: anyhow::Error = error.into();
        assert!(anyhow_error.to_string().contains("cursor encoding failure"));
    }
    fn filters() -> Filters {
        Filters {
            search: Some("Ada".into()),
        }
    }
    fn row(id: u64) -> Position {
        Position {
            sort: Sort::Name,
            value: format!("name-{id}"),
            id,
        }
    }
    fn query(
        limit: u16,
        after: Option<&str>,
        key: &CursorSigner,
    ) -> Result<PageQuery<Users>, PaginationError> {
        PageQuery::<Users>::new(limit, Sort::Name, SortDirection::Asc, filters(), after, key)
    }
    fn assert_invalid(error: PaginationError) {
        match error {
            PaginationError::InvalidCursor => (),
            other => panic!("expected generic bad request, got {other:?}"),
        }
    }

    #[test]
    fn signed_cursor_round_trip_and_page_size_can_change() {
        let key = signer(7);
        let first = query(2, None, &key).unwrap();
        assert_eq!(first.fetch_limit(), 3);
        let page = first.into_page(vec![row(1), row(2), row(3)], &key).unwrap();
        assert_eq!(page.items.len(), 2);
        assert_eq!(page.items[1].id, 2);
        assert!(page.has_more);
        let next = page.next_cursor.unwrap();
        assert!(next.starts_with("v1."));
        assert!(!next.contains('='));
        assert_eq!(query(5, Some(&next), &key).unwrap().after.unwrap().id, 2);
    }

    #[test]
    fn cursor_is_bound_to_resource_key_sort_direction_and_filters() {
        let key = signer(3);
        let token = query(2, None, &key)
            .unwrap()
            .into_page(vec![row(1), row(2), row(3)], &key)
            .unwrap()
            .next_cursor
            .unwrap();
        assert_invalid(
            PageQuery::<Teams>::new(
                2,
                Sort::Name,
                SortDirection::Asc,
                filters(),
                Some(&token),
                &key,
            )
            .unwrap_err(),
        );
        assert_invalid(query(2, Some(&token), &signer(4)).unwrap_err());
        assert_invalid(
            PageQuery::<Users>::new(
                2,
                Sort::Id,
                SortDirection::Asc,
                filters(),
                Some(&token),
                &key,
            )
            .unwrap_err(),
        );
        assert_invalid(
            PageQuery::<Users>::new(
                2,
                Sort::Name,
                SortDirection::Desc,
                filters(),
                Some(&token),
                &key,
            )
            .unwrap_err(),
        );
        assert_invalid(
            PageQuery::<Users>::new(
                2,
                Sort::Name,
                SortDirection::Asc,
                Filters { search: None },
                Some(&token),
                &key,
            )
            .unwrap_err(),
        );
    }

    #[test]
    fn rejects_tampering_unsupported_version_unsigned_malformed_and_oversized_tokens() {
        let key = signer(1);
        let token = query(1, None, &key)
            .unwrap()
            .into_page(vec![row(1), row(2)], &key)
            .unwrap()
            .next_cursor
            .unwrap();
        let parts: Vec<_> = token.split('.').collect();
        let payload = parts[1];
        let changed_payload = format!("v1.{}.{}", URL_SAFE_NO_PAD.encode(b"{}"), parts[2]);
        let changed_signature = format!("v1.{payload}.{}", URL_SAFE_NO_PAD.encode([0_u8; 32]));
        for bad in [
            changed_payload,
            changed_signature,
            format!("v2.{payload}.{}", parts[2]),
            "e30".into(),
            "!".into(),
            "a".repeat(MAX_CURSOR_LENGTH + 1),
        ] {
            assert_invalid(query(1, Some(&bad), &key).unwrap_err());
        }
    }

    #[test]
    fn rejects_unknown_envelope_fields_and_sort_mismatched_position_even_with_valid_signature() {
        let key = signer(8);
        let mut unknown: serde_json::Value = serde_json::from_slice(
            &serde_json::to_vec(&CursorEnvelope {
                version: CURSOR_VERSION,
                resource: Users::RESOURCE.into(),
                sort: Sort::Name,
                direction: SortDirection::Asc,
                filters: filters(),
                position: row(2),
            })
            .unwrap(),
        )
        .unwrap();
        unknown["extra"] = serde_json::json!(true);
        let token = signed_json(serde_json::to_vec(&unknown).unwrap(), &key);
        assert_invalid(query(1, Some(&token), &key).unwrap_err());

        let mut envelope = CursorEnvelope {
            version: CURSOR_VERSION,
            resource: Users::RESOURCE.into(),
            sort: Sort::Name,
            direction: SortDirection::Asc,
            filters: filters(),
            position: row(2),
        };
        envelope.position.sort = Sort::Id;
        let token = signed_json(serde_json::to_vec(&envelope).unwrap(), &key);
        assert_invalid(query(1, Some(&token), &key).unwrap_err());
    }

    fn signed_json(json: Vec<u8>, key: &CursorSigner) -> String {
        let payload = URL_SAFE_NO_PAD.encode(json);
        signed_payload(&payload, key)
    }

    fn signed_payload(payload: &str, key: &CursorSigner) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(&key.0).unwrap();
        mac.update(SIGNING_DOMAIN);
        mac.update(payload.as_bytes());
        format!(
            "v1.{payload}.{}",
            URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
        )
    }

    #[test]
    fn authenticated_payloads_still_require_valid_encoding_schema_and_domain() {
        let key = signer(6);
        let envelope = CursorEnvelope {
            version: CURSOR_VERSION,
            resource: Users::RESOURCE.into(),
            sort: Sort::Name,
            direction: SortDirection::Asc,
            filters: filters(),
            position: row(2),
        };
        let original = serde_json::to_value(&envelope).unwrap();
        for altered in [
            {
                let mut p = original.clone();
                p["version"] = serde_json::json!(2);
                p
            },
            {
                let mut p = original.clone();
                p["position"]["extra"] = serde_json::json!(true);
                p
            },
            {
                let mut p = original.clone();
                p["position"]["id"] = serde_json::json!("not-an-integer");
                p
            },
        ] {
            assert_invalid(
                query(
                    1,
                    Some(&signed_json(serde_json::to_vec(&altered).unwrap(), &key)),
                    &key,
                )
                .unwrap_err(),
            );
        }
        assert_invalid(query(1, Some(&signed_json(b"{".to_vec(), &key)), &key).unwrap_err());
        assert_invalid(query(1, Some(&signed_payload("!invalid-base64", &key)), &key).unwrap_err());

        let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&envelope).unwrap());
        let mut mac = Hmac::<Sha256>::new_from_slice(&key.0).unwrap();
        mac.update(b"another.application.token.v1.");
        mac.update(payload.as_bytes());
        let token = format!(
            "v1.{payload}.{}",
            URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
        );
        assert_invalid(query(1, Some(&token), &key).unwrap_err());
    }

    #[test]
    fn pagination_handles_empty_final_exact_and_limit_plus_one_pages() {
        let key = signer(2);
        let empty = query(2, None, &key)
            .unwrap()
            .into_page(vec![], &key)
            .unwrap();
        assert!(empty.items.is_empty());
        assert!(!empty.has_more);
        assert!(empty.next_cursor.is_none());

        let exact = query(2, None, &key)
            .unwrap()
            .into_page(vec![row(1), row(2)], &key)
            .unwrap();
        assert_eq!(exact.items.len(), 2);
        assert!(!exact.has_more);
        assert!(exact.next_cursor.is_none());

        let extra = query(2, None, &key)
            .unwrap()
            .into_page(vec![row(1), row(2), row(3)], &key)
            .unwrap();
        assert_eq!(extra.items.len(), 2);
        assert!(extra.has_more);
        assert_eq!(
            extra
                .next_cursor
                .as_deref()
                .and_then(|token| query(2, Some(token), &key).ok())
                .and_then(|q| q.after)
                .unwrap()
                .id,
            2
        );
    }

    #[test]
    fn validates_limit_and_signer_key_length_and_redacts_debug() {
        assert_eq!(default_page_limit(), DEFAULT_PAGE_LIMIT);
        assert_eq!(DEFAULT_PAGE_LIMIT, 20);
        let key = signer(9);
        for limit in [0, 101, u16::MAX] {
            assert_invalid(query(limit, None, &key).unwrap_err());
        }
        assert!(CursorSigner::from_base64(&STANDARD.encode([0_u8; 31])).is_err());
        assert!(CursorSigner::from_base64(&STANDARD.encode([0_u8; 33])).is_err());
        assert!(CursorSigner::from_base64("").is_err());
        assert!(CursorSigner::from_base64(&"!".repeat(44)).is_err());
        assert!(CursorSigner::from_base64(&STANDARD.encode([5_u8; 32])).is_ok());
        assert!(!format!("{key:?}").contains(&STANDARD.encode([9_u8; 32])));
    }
}
