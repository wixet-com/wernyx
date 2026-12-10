# Keyset pagination and signed cursors

## Contract

The core implements forward continuation, without OFFSET or a total COUNT. `PageRequest<Sort>` declares the standard parameters once: `limit` (20 by default, 1–100), `after` (1–4096 bytes), the closed enum of `sort` fields (its `Default` variant) and `direction` (`asc`/`desc`, `desc` by default). `ListQuery<Sort, Filters>` adds the resource's filters to them in the query string and in OpenAPI. It reads a JSON object with the same rules, and with the `mcp` feature it implements `JsonSchema`, so an MCP listing tool takes the same `ListQuery` as its REST operation (see «Tool design» in [`guides::mcp`](crate::guides::mcp)). The application chooses filters, fields and default order; the examples in this codebase use `id desc`.

The `CursorPage<T>` response contains `items`, `next_cursor` and `has_more`. Keep filters and order when sending `after`; changing `limit` is allowed. Query `limit + 1` rows and return at most `limit`; the cursor is built from the last returned row, not from the extra one. `next_cursor` is always present: `null` on the last page, exactly when `has_more` is `false`.

The order needs a unique and stable tie-breaker, usually the ID in the same direction. The continuation comparison, ORDER BY, collation and indexes must match. There is no snapshot between requests: modifying sort fields can move rows. UUIDv7 does not replace a creation date nor guarantee a global transaction order.

## Types and responsibilities

- Each repository defines its filters struct and its keyset specification with `wx_api::keyset!` (see «Keyset specification»), with a unique `RESOURCE`. Do not expose new columns automatically nor accept free SQL names from the client.
- `PageQuery<Spec>` verifies the cursor and its context, computes `fetch_limit()`, trims results and signs the continuation with `into_page(rows, signer)`.
- The use case builds the authorized filters and orchestrates the query. The repository runs parameterized SQL and applies its access restrictions on every page.
- HTTP DTOs declare only the filters, with `#[wx_api::dto]`, and are used as `ListQuery<Sort, Filters>` (`NoFilters` when there are none). Do not redeclare `limit`, `after`, `sort` or `direction`, nor duplicate their checks in the use case or in `position_matches`, nor create per-entity cursor formats.
- `PageQuery::new(page, filters, signer)` validates the `PageRequest` again, so callers outside HTTP (MCP tools, jobs) get the same rules; they start from `PageRequest::first()`.
- `position_matches` only checks that the position variant is the one of the requested sort: the cursor is signed, so its values came from a row this server returned.
- `PaginationError` is independent of HTTP. `ApplicationError` and its conversion to `ApiError` keep the common error envelope without bringing Axum into use cases.

Filters and search semantics belong to each application. If it supports case-insensitive literal filters, it must implement them as such in SQL and test `%`, `_`, Unicode and the relevant collation; the signature does not define that semantics.

## SQL with stable plans

Prepared statements can run with a **generic plan**, computed without knowing the parameter values. PostgreSQL chooses it by cost after several executions; do not rely on it not doing so. A condition that mixes a parameter with columns, such as `NOT $has_after OR (field, id) > ($value, $id)`, cannot be used as an index condition in that plan: each page scans and discards all previous ones, like an OFFSET. Measured with 300 000 rows: 0.6 ms with a custom plan versus 282 ms with a generic plan on a deep page.

Write each combination of field and direction with two mutually exclusive branches, conditioned only by the parameter, and the filters only once:

```sql
WITH filtered AS NOT MATERIALIZED (
    SELECT id, name FROM items
    WHERE owner_id = :owner_id
      AND strpos(lower(name), lower(:filter_name::text)) > 0
)
SELECT id, name FROM (
    (SELECT * FROM filtered
     WHERE :has_after::boolean AND (name, id) > (:after_name::text, :after_id::uuid)
     ORDER BY name ASC, id ASC LIMIT :page_limit::bigint)
    UNION ALL
    (SELECT * FROM filtered
     WHERE NOT :has_after::boolean
     ORDER BY name ASC, id ASC LIMIT :page_limit::bigint)
) page
ORDER BY name ASC, id ASC;
```

- A condition that depends only on parameters is evaluated once (`One-Time Filter`): the branch that does not apply is not executed. In the other one, the position reaches the index as `Index Cond` with a generic plan too.
- `NOT MATERIALIZED` is mandatory: without it, a CTE used twice is materialized and loses the index.
- The outer `ORDER BY` guarantees the order of the result; PostgreSQL resolves it with `Merge Append` over the two already sorted branches, without sorting rows.
- Putting the cursor branch first keeps the parameter order (filters, `has_after`, position, limit).
- Each sort field needs two queries (`asc` and `desc`) and an index `(scope..., field, id)`. Filters do not multiply queries: they go inside the CTE, with empty meaning absent. Do not use dynamic SQL or `ORDER BY CASE`, which prevents using the index.
- This pattern needs no session settings such as `plan_cache_mode`.

### Filters and indexes

- **Equality, enum or range**: include the field in the index before the sort field, `(scope, filter, field, id)`, and use this template.
- **Text ("contains", "starts with")**: choose with the table in the next section.

Check the plans with `EXPLAIN (GENERIC_PLAN)` against a database with volume and statistics (`ANALYZE`): the cursor position must appear in `Index Cond` and there must be no `Sort` nodes or sequential scans.

## Text search

### Why the normal index is not enough

A B-tree index stores values in order, like a dictionary: it quickly finds an equality, a prefix (`LIKE 'An%'`) or a range. A substring ("contains 'ana'") can be in "Ana", "Mariana" or "Banana", spread all over the index, so the B-tree cannot jump to them. That is what the **trigram** index is for (`pg_trgm`, an official module shipped with PostgreSQL and available in the usual managed services): it splits each text into groups of three characters and finds the rows that contain the searched pieces.

Neither index alone is enough to search **and** paginate in order. Measured with one million rows and a generic plan:

| Term | Matches | Sorted index + filter | Trigrams only | Hybrid |
|---|---|---|---|---|
| frequent | 500 000 | 0.5 ms | 700–870 ms | 1–1.5 ms |
| medium | 10 000 | 8 ms | 27–30 ms | 3–11 ms |
| rare | 20 | 500–1 300 ms | 0.8 ms | 17–28 ms |
| nonexistent | 0 | — | 0.6 ms | 1–24 ms |

- Scanning the sorted index and discarding non-matching rows costs in proportion to the discarded rows: instant if the term is frequent, extremely slow if it is rare.
- Trigrams cost in proportion to the number of matches, which must also be sorted: instant if the term is rare, slow if it is frequent.
- PostgreSQL cannot choose between the two with a generic plan, because it does not know the term. With custom plans it also gets it wrong when the data is correlated. Counting the matches first to decide costs 120 ms with a frequent term.

### Which solution to use

Apply the first row that fits:

| Case | Solution |
|---|---|
| The listing is bounded by an indexed scope (owner, tenant, parent) | Stable template with `strpos(lower(field), lower(:filter)) > 0` inside the CTE: it scans at most the rows of the scope |
| Global table, "starts with" | B-tree with `text_pattern_ops` and the stable template |
| Global table, "contains" | **Hybrid search template** with `pg_trgm` |
| Words with stems, relevance, typo or accent tolerance | Stop and agree (full-text search, `unaccent` or an external engine) |

### Hybrid search template

A single statement per sort field and direction:

1. `scanned` scans the sorted index from the cursor with a row **budget** ([`SEARCH_SCAN_BUDGET`](crate::pagination::SEARCH_SCAN_BUDGET), 10 000).
2. `fast` filters that scan and stops as soon as it fills the page. This is the usual case.
3. `decision` enables the fallback only if `fast` did not fill the page **and** the scan exhausted the budget. If it reached the end of the table, `fast` is already the complete result.
4. `matches` gets the matches with the trigram index and the final branch sorts them from the cursor. It only runs with the fallback, which only happens when there are few matches: the worst case is around 25 ms with one million rows.

```sql
WITH scanned AS NOT MATERIALIZED (
    SELECT * FROM (
        (SELECT id, first_name, last_name FROM users
         WHERE :has_after::boolean AND (first_name, id) > (:after_value::text, :after_id::uuid)
         ORDER BY first_name ASC, id ASC LIMIT :scan_budget::bigint)
        UNION ALL
        (SELECT id, first_name, last_name FROM users
         WHERE NOT :has_after::boolean
         ORDER BY first_name ASC, id ASC LIMIT :scan_budget::bigint)
    ) s
),
fast AS MATERIALIZED (
    SELECT * FROM scanned
    WHERE first_name ILIKE :first_name_pattern::text AND last_name ILIKE :last_name_pattern::text
    ORDER BY first_name ASC, id ASC LIMIT :page_limit::bigint
),
decision AS MATERIALIZED (
    SELECT (SELECT count(*) FROM fast) < :page_limit::bigint
       AND (SELECT count(*) FROM scanned) = :scan_budget::bigint AS fallback
),
matches AS MATERIALIZED (
    SELECT id, first_name, last_name FROM users
    WHERE (first_name || ' ' || last_name) ILIKE :first_name_pattern::text
      AND (first_name || ' ' || last_name) ILIKE :last_name_pattern::text
      AND first_name ILIKE :first_name_pattern::text
      AND last_name ILIKE :last_name_pattern::text
)
SELECT id, first_name, last_name FROM (
    (SELECT * FROM fast WHERE NOT (SELECT fallback FROM decision))
    UNION ALL
    (SELECT * FROM matches
     WHERE (SELECT fallback FROM decision)
       AND (NOT :has_after::boolean OR (first_name, id) > (:after_value::text, :after_id::uuid))
     ORDER BY first_name ASC, id ASC LIMIT :page_limit::bigint)
) page
ORDER BY first_name ASC, id ASC;
```

Accompanying schema:

```sql
CREATE EXTENSION IF NOT EXISTS pg_trgm WITH SCHEMA public;
CREATE INDEX users_first_name_id_idx ON users (first_name, id);  -- one per sort field
CREATE INDEX users_search_trgm_idx ON users
    USING gin ((first_name || ' ' || last_name) public.gin_trgm_ops);
```

Each detail avoids a measured failure; do not simplify:

| Detail | Without it |
|---|---|
| `scanned` is `NOT MATERIALIZED` | It is fully materialized and `fast` has to sort it: it always scans the 10 000 rows |
| `fast`, `decision` and `matches` are `MATERIALIZED` | The fallback is merged into the main plan: it scans the sorted index instead of the trigram one and may launch parallel workers, whose startup (~15 ms) is paid even if the branch does not run |
| `count(fast)` comes before `count(scanned)` in the `AND` | The window is counted even when the page is already full |
| The `fast` branch is conditioned by `NOT fallback` | With the fallback, its rows would be returned twice |
| **A single** trigram index on the expression with all searchable fields, and one condition per filter on that expression | With one index per column, or a multi-column one, an empty filter (`'%'`) forces a scan of the whole index of its column: 250 ms instead of 0.7 ms. On the same expression, PostgreSQL ignores the empty condition |
| The exact per-column conditions (`first_name ILIKE …`) in addition to those on the expression | The expression only preselects candidates; without the exact ones, a term could match across two fields |
| Extension `WITH SCHEMA public` and operator `public.gin_trgm_ops` | The index depends on the `search_path`; tests in isolated schemas would fail or drop the extension |

With a single searchable field, the index is `USING gin (field public.gin_trgm_ops)` and `matches` filters only `field ILIKE :pattern`.

### Parameters and validation

- Patterns are built with [`database::contains_pattern`](crate::database::contains_pattern): `%`, `_` and `\` in the value stop being wildcards and an absent filter becomes `'%'`. Without filters, the same query serves for browsing: `fast` fills the page and the fallback never triggers.
- `:scan_budget` always receives [`SEARCH_SCAN_BUDGET`](crate::pagination::SEARCH_SCAN_BUDGET).
- Each filter requires **at least 3 characters** (`#[validate(length(min = 3, max = …))]`, `422` otherwise): with fewer there are no trigrams and the fallback would scan the table.
- Filters remain part of the cursor's signed context, as in the stable template.

### Limits

- **Correlation:** if the matches of a frequent term are clustered far from the cursor (all at the end of the order), the pages before the cluster pay for the fallback with all its matches. This is uncommon and is bounded by `REQUEST_TIMEOUT_SECONDS`.
- **Cost per page:** the worst case grows with the table size, roughly with its square root. With tens of millions of rows, measure before adopting it.
- **Accents:** `camion` does not find `camión`. It requires `unaccent` and an immutable function: agree on it first.
- **Relevance ordering:** outside this template.

### Tests

- `postgres_list_query_plans` recognizes the template by `:scan_budget` and requires, with a generic plan: in `fast`, the position in `Index Cond`, both `:has_after` branches and no `Sort`; in `matches`, a `Bitmap Index Scan` on a `*_trgm_idx` index; in the whole plan, no sequential scans or parallel workers. Name the index `<table>_search_trgm_idx`.
- The integration test must insert more rows than the budget **before** a few matches, so that the fallback runs, and compare all variants and pages with a reference query.

## HMAC

`CURSOR_HMAC_KEY` contains 32 random bytes encoded in standard Base64. There is no default key. Generate it once and store it securely:

```sh
openssl rand -base64 32
```

Share it between instances; do not regenerate it on every startup or store it in Git or logs. The key and the cursors are not login tokens or JWT keys.

Format: `v1.<payload-base64url>.<signature-base64url>`, without padding. HMAC-SHA256 signs the payload with domain/version. The payload contains version, resource, normalized filters, order, direction and position; it does not contain the page limit.

The signature is verified with the cryptographic library and a constant-time comparison **before deserializing the payload**. Corrupted cursors, unsigned ones, and those of another resource or context are rejected. The HTTP layer translates these failures to `400 invalid_cursor` without distinguishing cryptographic details. The internal limit is 4096 bytes; HTTP integrations must also validate that `after` is not empty and its length, returning `422` for violated input constraints.

HMAC provides integrity, **not confidentiality**: the payload is readable. Do not put secrets in it. Rotating the key invalidates previous cursors; there are no multiple keys or automatic time-based expiry.

## Keyset specification

`wx_api::keyset!` declares a listing's sortable fields once and generates the sort enum, the position in the cursor, the `PaginationSpec` and the `PageQuery` alias (decision 0012):

```rust,ignore
wx_api::keyset! {
    /// Users by id (the default), first name or last name.
    pub UserPagination {
        row: UserRecord,
        resource: "users",
        filters: UserFilters,
        id: Uuid,
        sort: { first_name: String, last_name: String },
    }
}
// UserSort { Id, FirstName, LastName }, UserPosition, UserPagination, UserListQuery
```

- `id` is the default sort and the tiebreaker of the others; list only the other fields, each with the type it has in the row (checked by the compiler).
- The sort's JSON values are the fields' names and the cursor's position is `{"field": "first_name", "value": …, "id": …}`, the same as a hand-written specification, so adopting it keeps cursors and contracts.
- The repository still selects one SQL statement per `(sort, direction)` with an exhaustive `match`, and each sort needs its index.

Write `PaginationSpec` by hand only for what the macro does not cover (another default order, a position with several values).

## Authorization

Bind to the cursor the scopes that bound the query, such as user, authorized parent or tenant. SQL must still apply those restrictions: a signed cursor does not prove access. Only share cursors between aliases with an identical resource and effective context. Do not reuse them across accounts or with changed filters/order.

## Integrate and verify

1. Define the typed row and filters, and the specification with `wx_api::keyset!`.
2. Declare the filters DTO with `#[wx_api::dto]` and the alias `type ListXRequest = ListQuery<XSort, ListXFilters>`; the handler passes `query.page` and the filters to the use case.
3. In the use case, set the authorized scope and build `PageQuery::new(page, filters, &signer)` with the shared signer.
4. Query at most `fetch_limit()` rows with parameterized SQL and consistent order and tie-breaker, following the [SQL with stable plans](#sql-with-stable-plans) template or, for "contains" filters on global tables, the [hybrid search](#hybrid-search-template) one.
5. Use `into_page` without reimplementing HMAC, encoding or trimming in the entity.
6. Test empty pages, exact limit and extra row; continuation, ties, both directions, filters, tampered tokens and foreign contexts. Test the real SQL against an isolated database, in addition to the HTTP and use case tests, and check its generic plan.
