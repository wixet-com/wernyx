//! Secure, resource-bound keyset pagination primitives.

use std::{fmt, marker::PhantomData};

use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use hmac::{Hmac, KeyInit, Mac};
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{self, DeserializeOwned, DeserializeSeed, IntoDeserializer, MapAccess, Visitor},
};
use sha2::Sha256;
use utoipa::{IntoParams, ToSchema};
use validator::{Validate, ValidationErrors};

use crate::error::ConfigError;

const MAX_CURSOR_LENGTH: usize = 4096;
const CURSOR_VERSION: u8 = 1;
/// Separates these signatures from any other use of the same key. It is fixed and neutral:
/// each application already has its own `CURSOR_HMAC_KEY`. Changing it invalidates all
/// issued cursors.
const SIGNING_DOMAIN: &[u8] = b"wx-api.pagination.cursor.v1.";

pub const DEFAULT_PAGE_LIMIT: u16 = 20;

/// Rows that the hybrid search scans in order before moving on to the trigram index
/// (`:scan_budget` in the `guides::pagination` template). Fixed for all queries: it bounds
/// the worst case to about 25 ms with a million rows.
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

/// A page of a listing. Built by [`PageQuery`]; it may gain fields without breaking the API.
///
/// `next_cursor` is always in the JSON: the `after` of the next page, or `null` on the last
/// one, exactly when `has_more` is `false`.
#[derive(Debug, Serialize, ToSchema)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
#[schema(
    description = "A page of results, in the requested order. Request the next one with \
                   `after` = `next_cursor` and the same filters and order."
)]
#[non_exhaustive]
pub struct CursorPage<T> {
    pub items: Vec<T>,
    /// The `after` of the next page; `null` on the last page.
    #[schema(required = true)]
    pub next_cursor: Option<String>,
    /// Whether there is a next page: `next_cursor` is not `null`.
    pub has_more: bool,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum SortDirection {
    Asc,
    #[default]
    Desc,
}

/// The standard query parameters of a listing: `limit`, `after`, `sort` and `direction`.
///
/// Their rules are declared here once: [`ListQuery`] extracts them from the query string, the
/// OpenAPI document shows them, and [`PageQuery::new`] enforces them again for callers that do
/// not go through HTTP (an MCP tool, a job). `S` is the closed enum of sortable fields of the
/// resource; its `Default` variant is the default order.
#[wx_api_macros::dto]
#[derive(Debug, Clone, Deserialize, IntoParams, Validate)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct PageRequest<S: ToSchema + Serialize + Default> {
    /// Maximum number of items in the page.
    #[serde(default = "default_page_limit")]
    #[validate(range(min = 1, max = 100))]
    pub limit: u16,
    /// `next_cursor` of the previous page, unchanged; keep its filters and order.
    #[validate(length(min = 1, max = 4096))]
    pub after: Option<String>,
    /// Field to sort by.
    #[serde(default)]
    #[param(inline)]
    pub sort: S,
    /// Sort direction.
    #[serde(default)]
    #[param(inline)]
    pub direction: SortDirection,
}

impl<S: ToSchema + Serialize + Default> PageRequest<S> {
    /// The first page with the default size and order, for callers outside HTTP; adjust the
    /// public fields as needed.
    pub fn first() -> Self {
        Self {
            limit: DEFAULT_PAGE_LIMIT,
            after: None,
            sort: S::default(),
            direction: SortDirection::default(),
        }
    }
}

/// The query string of a listing: the standard [`PageRequest`] parameters and the resource's
/// own filters `F`.
///
/// Use it with [`ValidatedQuery`](crate::http::ValidatedQuery) and in the `params(...)` of
/// `#[utoipa::path]`, usually through an alias:
///
/// ```
/// # use serde::{Deserialize, Serialize};
/// # use utoipa::{IntoParams, ToSchema};
/// # use validator::Validate;
/// use wx_api::pagination::ListQuery;
///
/// #[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, ToSchema)]
/// #[serde(rename_all = "snake_case")]
/// pub enum ProductSort {
///     #[default]
///     Id,
///     Name,
/// }
///
/// #[wx_api::dto]
/// #[derive(Debug, Deserialize, IntoParams, Validate)]
/// #[into_params(parameter_in = Query)]
/// #[serde(deny_unknown_fields)]
/// pub struct ProductFilters {
///     #[validate(length(min = 1, max = 100))]
///     pub name: Option<String>,
/// }
///
/// pub type ListProductsRequest = ListQuery<ProductSort, ProductFilters>;
/// ```
///
/// The page parameters (`limit`, `after`, `sort`, `direction`) go to `page`; every other
/// parameter goes to `filters`, so `#[serde(deny_unknown_fields)]` on `F` still rejects
/// unknown ones. `F` must not have fields with those four names. A listing without filters
/// uses [`NoFilters`].
///
/// It is read from a query string and also from a JSON object, with the same rules: an MCP
/// tool that lists takes `ListQuery<S, F>` as its input (with the `mcp` feature it implements
/// `JsonSchema`: one object with the page properties and those of `F`), so REST and MCP share one input
/// type.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ListQuery<S: ToSchema + Serialize + Default, F = NoFilters> {
    pub page: PageRequest<S>,
    pub filters: F,
}

/// Filters of a listing that has none: any parameter besides the page ones is rejected.
#[derive(Debug, Clone, Default, Deserialize, IntoParams, Validate)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct NoFilters {}

impl<'de, S, F> Deserialize<'de> for ListQuery<S, F>
where
    S: ToSchema + Serialize + DeserializeOwned + Default,
    F: DeserializeOwned,
{
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(ListQueryVisitor(PhantomData))
    }
}

/// Reads the parameters in one pass: each page parameter is decoded into its field as it comes,
/// with the format's own rules (a query string parses `limit=20`, JSON requires a number), and
/// `F` reads every other one, so its `deny_unknown_fields` and defaults keep working. Nothing is
/// buffered as text, which is what breaks `#[serde(flatten)]` with query strings.
struct ListQueryVisitor<S, F>(PhantomData<(S, F)>);

impl<'de, S, F> Visitor<'de> for ListQueryVisitor<S, F>
where
    S: ToSchema + Serialize + DeserializeOwned + Default,
    F: DeserializeOwned,
{
    type Value = ListQuery<S, F>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("the parameters of a listing")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut page = PageFields::default();
        let filters = F::deserialize(FilterDeserializer {
            map: &mut map,
            page: &mut page,
        })?;
        // A filters type that does not read the map leaves the rest for the page.
        while let Some(key) = map.next_key::<String>()? {
            if !page.read(&key, &mut map)? {
                return Err(de::Error::unknown_field(&key, PageFields::<S>::NAMES));
            }
        }
        Ok(ListQuery {
            page: page.into_request(),
            filters,
        })
    }
}

/// The page parameters read so far.
struct PageFields<S> {
    limit: Option<u16>,
    after: Option<Option<String>>,
    sort: Option<S>,
    direction: Option<SortDirection>,
}

impl<S> Default for PageFields<S> {
    fn default() -> Self {
        Self {
            limit: None,
            after: None,
            sort: None,
            direction: None,
        }
    }
}

impl<S: ToSchema + Serialize + DeserializeOwned + Default> PageFields<S> {
    /// The fields of [`PageRequest`]; `page_parameters_are_the_page_request_fields` checks that
    /// they match its documented parameters.
    const NAMES: &'static [&'static str] = &["limit", "after", "sort", "direction"];

    /// Reads the value of `key` if it is a page parameter.
    fn read<'de, A: MapAccess<'de>>(&mut self, key: &str, map: &mut A) -> Result<bool, A::Error> {
        fn once<T, E: de::Error>(
            slot: &mut Option<T>,
            value: T,
            name: &'static str,
        ) -> Result<(), E> {
            match slot.replace(value) {
                Some(_) => Err(E::duplicate_field(name)),
                None => Ok(()),
            }
        }
        match key {
            "limit" => once(&mut self.limit, map.next_value()?, "limit")?,
            "after" => once(&mut self.after, map.next_value()?, "after")?,
            "sort" => once(&mut self.sort, map.next_value()?, "sort")?,
            "direction" => once(&mut self.direction, map.next_value()?, "direction")?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Absent parameters take the values of [`PageRequest::first`], the same ones its
    /// `#[serde(default)]` attributes document (`list_query_defaults_are_the_page_request_ones`).
    fn into_request(self) -> PageRequest<S> {
        let mut request = PageRequest::first();
        if let Some(limit) = self.limit {
            request.limit = limit;
        }
        request.after = self.after.flatten();
        if let Some(sort) = self.sort {
            request.sort = sort;
        }
        if let Some(direction) = self.direction {
            request.direction = direction;
        }
        request
    }
}

/// `F`'s view of the parameters: the same map without the page ones.
struct FilterDeserializer<'a, A, S> {
    map: &'a mut A,
    page: &'a mut PageFields<S>,
}

impl<'de, A, S> Deserializer<'de> for FilterDeserializer<'_, A, S>
where
    A: MapAccess<'de>,
    S: ToSchema + Serialize + DeserializeOwned + Default,
{
    type Error = A::Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, A::Error> {
        visitor.visit_map(self)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
        option unit unit_struct newtype_struct seq tuple tuple_struct map struct enum identifier
        ignored_any
    }
}

impl<'de, A, S> MapAccess<'de> for FilterDeserializer<'_, A, S>
where
    A: MapAccess<'de>,
    S: ToSchema + Serialize + DeserializeOwned + Default,
{
    type Error = A::Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, A::Error> {
        while let Some(key) = self.map.next_key::<String>()? {
            if !self.page.read(&key, self.map)? {
                return seed.deserialize(key.into_deserializer()).map(Some);
            }
        }
        Ok(None)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, A::Error> {
        self.map.next_value_seed(seed)
    }
}

#[cfg(feature = "mcp")]
impl<S, F> schemars::JsonSchema for ListQuery<S, F>
where
    S: ToSchema + Serialize + Default + schemars::JsonSchema,
    F: schemars::JsonSchema,
{
    fn schema_name() -> std::borrow::Cow<'static, str> {
        format!("ListQuery_{}_{}", S::schema_name(), F::schema_name()).into()
    }

    fn inline_schema() -> bool {
        true
    }

    /// One object with the page properties and the filters', and the filters' policy for
    /// unknown properties (`deny_unknown_fields` rejects them).
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let mut schema = PageRequest::<S>::json_schema(generator);
        let filters = F::json_schema(generator);
        if let Some(object) = schema.as_object_mut() {
            for key in ["properties", "required"] {
                let Some(extra) = filters.get(key) else {
                    continue;
                };
                match (object.get_mut(key), extra) {
                    (Some(serde_json::Value::Object(own)), serde_json::Value::Object(extra)) => {
                        own.extend(extra.clone());
                    }
                    (Some(serde_json::Value::Array(own)), serde_json::Value::Array(extra)) => {
                        own.extend(extra.iter().cloned());
                    }
                    _ => {
                        object.insert(key.to_owned(), extra.clone());
                    }
                }
            }
            match filters.get("additionalProperties") {
                Some(policy) => object.insert("additionalProperties".to_owned(), policy.clone()),
                None => object.remove("additionalProperties"),
            };
            object.remove("title");
        }
        schema
    }
}

impl<S: ToSchema + Serialize + Default, F: Validate> Validate for ListQuery<S, F> {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut errors = self.page.validate().err().unwrap_or_default();
        if let Err(filters) = self.filters.validate() {
            errors.errors_mut().extend(filters.into_errors());
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

impl<S, F> IntoParams for ListQuery<S, F>
where
    S: ToSchema + Serialize + Default,
    F: IntoParams,
{
    fn into_params(
        parameter_in_provider: impl Fn() -> Option<utoipa::openapi::path::ParameterIn>,
    ) -> Vec<utoipa::openapi::path::Parameter> {
        let mut parameters = PageRequest::<S>::into_params(&parameter_in_provider);
        parameters.extend(F::into_params(parameter_in_provider));
        parameters
    }
}

/// Entity-specific data needed to encode and validate a keyset cursor.
pub trait PaginationSpec: fmt::Debug + Clone {
    type Row;
    /// Closed enum of sortable fields; its `Default` variant is the default order.
    type Sort: fmt::Debug + Clone + PartialEq + Default + Serialize + DeserializeOwned + ToSchema;
    type Filters: fmt::Debug + Clone + PartialEq + Serialize + DeserializeOwned;
    type Position: fmt::Debug + Clone + Serialize + DeserializeOwned;

    const RESOURCE: &'static str;

    fn position(row: &Self::Row, sort: &Self::Sort) -> Self::Position;
    /// Whether `position` is the variant `sort` produces. The cursor is signed, so its values
    /// came from [`position`](Self::position) and do not need checking again here.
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

    /// Key from `CURSOR_HMAC_KEY`; the error ([`ConfigError::setting`] = `CURSOR_HMAC_KEY`)
    /// does not include the value.
    pub fn from_base64(encoded: &str) -> Result<Self, ConfigError> {
        // Do not include the value or decoder errors in startup messages.
        let invalid = |message: &'static str| ConfigError::of("CURSOR_HMAC_KEY", message);
        if encoded.len() != 44 {
            return Err(invalid(
                "CURSOR_HMAC_KEY must encode exactly 32 bytes in standard Base64",
            ));
        }
        let decoded = STANDARD
            .decode(encoded)
            .map_err(|_| invalid("CURSOR_HMAC_KEY is not valid standard Base64"))?;
        let key: [u8; 32] = decoded
            .try_into()
            .map_err(|_| invalid("CURSOR_HMAC_KEY must encode exactly 32 bytes"))?;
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
    /// Verifies the cursor of `page` against its order and the `filters`. The rules of
    /// [`PageRequest`] are checked again, for callers that do not extract it from HTTP; they
    /// fail as [`PaginationError::InvalidCursor`].
    pub fn new(
        page: PageRequest<P::Sort>,
        filters: P::Filters,
        signer: &CursorSigner,
    ) -> Result<Self, PaginationError> {
        page.validate()
            .map_err(|_| PaginationError::InvalidCursor)?;
        let PageRequest {
            limit,
            after,
            sort,
            direction,
        } = page;
        let after = after
            .map(|token| decode_cursor::<P>(&token, &sort, direction, &filters, signer))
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

    #[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
    enum Sort {
        #[default]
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
    fn page_parameters_are_the_page_request_fields() {
        let documented: Vec<String> = PageRequest::<Sort>::into_params(|| None)
            .into_iter()
            .map(|parameter| parameter.name)
            .collect();
        assert_eq!(documented, PageFields::<Sort>::NAMES);
    }

    #[test]
    fn list_query_defaults_are_the_page_request_ones() {
        let request: PageRequest<Sort> = serde_json::from_value(serde_json::json!({})).unwrap();
        let query: ListQuery<Sort> = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(query.page.limit, request.limit);
        assert_eq!(query.page.after, request.after);
        assert_eq!(query.page.sort, request.sort);
        assert_eq!(query.page.direction, request.direction);
    }

    #[test]
    fn documented_page_rules_match_the_internal_limits() {
        let parameters = serde_json::to_value(PageRequest::<Sort>::into_params(|| None)).unwrap();
        let schema = |name: &str| {
            parameters
                .as_array()
                .unwrap()
                .iter()
                .find(|parameter| parameter["name"] == name)
                .unwrap()["schema"]
                .clone()
        };
        assert_eq!(schema("limit")["default"], DEFAULT_PAGE_LIMIT);
        assert_eq!(schema("after")["maxLength"], MAX_CURSOR_LENGTH);
        let first = PageRequest::<Sort>::first();
        assert_eq!(first.limit, DEFAULT_PAGE_LIMIT);
        assert!(first.validate().is_ok());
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
        PageQuery::<Users>::new(
            request(limit, Sort::Name, SortDirection::Asc, after),
            filters(),
            key,
        )
    }
    fn request(
        limit: u16,
        sort: Sort,
        direction: SortDirection,
        after: Option<&str>,
    ) -> PageRequest<Sort> {
        PageRequest {
            limit,
            after: after.map(str::to_owned),
            sort,
            direction,
        }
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
                request(2, Sort::Name, SortDirection::Asc, Some(&token)),
                filters(),
                &key,
            )
            .unwrap_err(),
        );
        assert_invalid(query(2, Some(&token), &signer(4)).unwrap_err());
        assert_invalid(
            PageQuery::<Users>::new(
                request(2, Sort::Id, SortDirection::Asc, Some(&token)),
                filters(),
                &key,
            )
            .unwrap_err(),
        );
        assert_invalid(
            PageQuery::<Users>::new(
                request(2, Sort::Name, SortDirection::Desc, Some(&token)),
                filters(),
                &key,
            )
            .unwrap_err(),
        );
        assert_invalid(
            PageQuery::<Users>::new(
                request(2, Sort::Name, SortDirection::Asc, Some(&token)),
                Filters { search: None },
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
