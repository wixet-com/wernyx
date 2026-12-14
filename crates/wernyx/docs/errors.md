# Business errors

Use cases return [`ApplicationError`](crate::application::ApplicationError) and the handler converts it into [`ApiError`](crate::http::ApiError) with `?`. Each variant has a single HTTP status and the same JSON envelope (`code`, `message`), without internal details.

## Which variant to use

Choose with this table, in order; the first row that fits decides:

| The operation cannot complete because… | Where it is decided | Result |
|---|---|---|
| The input breaks a rule that depends **only on the request** (format, length, range, consistency between fields) | HTTP boundary, with `validator` (including `#[validate(schema)]` for cross-field rules) | `422 validation_error` |
| The resource does not exist, or the identity **must not know it exists** (it belongs to another owner) | Use case or SQL with the owner | `ApplicationError::NotFound` → `404` |
| The identity **may know the resource exists**, but cannot perform that operation (it can read it, but not edit it) | Use case | `ApplicationError::Forbidden` → `403` |
| It clashes with the **stored state**: duplicate, has dependents, a state that no longer allows it, quota exhausted | SQL (constraint or conditional statement), translated in the adapter | A [`ConflictCode`](crate::application::ConflictCode) → `ApplicationError::Conflict` → `409` |
| Technical failure: database, network, unexpected data | Adapter | `ApplicationError::Internal` (via `?`) → `500`, or `503` if PostgreSQL is unavailable (see "Technical errors") |

There is no generic "business rule" variant. A rule that only looks at the request is input validation; a rule that looks at stored data is a conflict.

Use `NotFound` instead of `Forbidden` when the response would reveal the existence of someone else's data. When in doubt between the two, `NotFound`.

## Conflicts

- `code` is stable, in `snake_case`, and describes the fact from the client's point of view: `email_taken`, `user_in_use`, `order_already_shipped`. It is part of the public contract: the client uses it to decide, so it is not renamed.
- `message` is a fixed English text to display or log. It is not translated or configured: the stable contract is `code` (and, in validation errors, the field and the `code` of each issue), and a client in another language translates from them. If that need arises, a translation in the core will be agreed rather than per-application messages. Both fields are `&'static str`: they never include received values, IDs or data from other rows.
- Each case is declared once, as a unit type that implements [`ConflictCode`](crate::application::ConflictCode) with its `CODE` and `MESSAGE`. The use case returns it (`Err(EmailTaken.into())`) and each handler that may answer it lists [`Conflicts<EmailTaken>`](crate::http::Conflicts) (or a tuple, `Conflicts<(EmailTaken, NameTaken)>`) in `responses(...)`: the `409` response gets the `code` enum and the message as its description. A module that propagates another module's conflict documents that module's type, so the type lives in its `api.rs`. A `409` written by hand panics in `routes!`, because its codes cannot be inferred.
- The use case builds the conflict from a **domain outcome enum** returned by the repository; the repository does not know `ApplicationError`.

### Detecting them without races

The database decides in the same statement that writes. Do not query first and write afterwards: between both calls another request can change the state.

1. **Own constraint** (`UNIQUE`, `CHECK`, `EXCLUDE`, or an FK of the table being written): declare it with an explicit name in the schema and translate its violation in the adapter with [`database::violated_constraint`](crate::database::violated_constraint):

   ```rust,ignore
   // domain/repository.rs
   pub enum UserCreation { Created(User), EmailTaken }

   // infrastructure/postgres_repository.rs
   match insert_user().bind(&client, &user.email, &user.name).one().await {
       Ok(row) => Ok(UserCreation::Created(row.into())),
       Err(error) if violated_constraint(&error) == Some("users_email_key") => {
           Ok(UserCreation::EmailTaken)
       }
       Err(error) => Err(error.into()),
   }

   // application/errors.rs, or api.rs if other modules propagate it
   pub struct EmailTaken;

   impl ConflictCode for EmailTaken {
       const CODE: &'static str = "email_taken";
       const MESSAGE: &'static str = "The email is already registered";
   }

   // application/use_cases.rs
   match self.repository.create(user).await? {
       UserCreation::Created(user) => Ok(user),
       UserCreation::EmailTaken => Err(EmailTaken.into()),
   }

   // features/create_user.rs
   #[wernyx::endpoint]
   #[utoipa::path(post, path = "/users", responses(
       (status = 201, description = "User created", body = User),
       Conflicts<EmailTaken>,
   ))]
   ```

   Always compare with the constraint name, never only with the SQLSTATE: another constraint of the same class is a different error and must still be `500`.

2. **Row referenced from another module** (deleting a user who still has orders): the FK is in the other module's table and its name is a detail of that module, so the parent's adapter does not compare it. Recognize the violation with [`database::is_referenced`](crate::database::is_referenced), which accepts both `ON DELETE RESTRICT` (23001) and `NO ACTION` (23503), and describe the fact without naming the other module:

   ```rust,ignore
   pub enum UserDeletion { Deleted, NotFound, InUse }

   match delete_user_by_id().bind(&client, &id).await {
       Ok(0) => Ok(UserDeletion::NotFound),
       Ok(_) => Ok(UserDeletion::Deleted),
       Err(error) if is_referenced(&error) => Ok(UserDeletion::InUse),
       Err(error) => Err(error.into()),
   }
   // → Err(UserInUse.into()): `409 user_in_use`, documented with `Conflicts<UserInUse>`
   ```

   Use it only in a statement that deletes the module's own rows or changes their key: there, that SQLSTATE can only mean that another table references them. If the client needs to know what prevents the deletion, the operation that explains it belongs to a module that knows both (see "Between modules" in `guides::application_structure`).

3. **State condition** (order not yet shipped, sufficient balance): `UPDATE … WHERE <condition> RETURNING` and distinguish "does not exist" from "does not qualify" in the same statement or with an outcome enum, as described in `guides::transactions`.

Test each conflict against PostgreSQL through the router: initial state, `409` response with its `code` and no changes.

## Error codes in the contract

Each error response in `/openapi.json` lists the `code`s it can carry, as an enum: the schema `ApiErrorResponse_not_found`, `ApiErrorResponse_account_not_linked_or_forbidden`… extends [`ApiErrorResponse`](crate::http::ApiErrorResponse) with them, and client generators turn it into a type per response. The core infers its own codes and those of the `ApplicationError` behind a declared status (`404` `not_found`, `403` `forbidden`), and takes the `409` ones from `Conflicts<...>`; the table is in `guides::components`, "Error responses added by the core".

Every `422` is `validation_error` with `errors` keyed by the path of each value (`name`, `address.city`, `items[0].name`; `__all__` for the request as a whole): a broken `validator` rule keeps its own issue `code` (`length`, `range`…), except a blank string under `length(min >= 1)`, which is `required` like a missing field (inputs are trimmed first), and a value that does not deserialize gets `required`, `invalid_type`, `unknown_field` or `invalid_value`, without repeating the received value. A body that is JSON is always a `422`, also for a value of the wrong kind for an enum (`null`, a number), which serde_json reports as a syntax error; only a body that is not JSON is `400 invalid_json`. A form can show both next to their field. A broken `length` or `range` rule also carries `params` with its limits (`min`, `max`, `equal`, `exclusive_min`, `exclusive_max`, as declared in the code), so the client can state them in its own language ("At most 100 characters"); other issues leave `params` out, and the received value is never included.

A valid identity without a local user answers `403 account_not_linked`, distinct from the `403 forbidden` of a use case: the client can offer to complete the sign-up.

## Technical errors

Errors the application does not expect (repositories, resolvers, the body of [`database::transaction`](crate::database::transaction), `build_app`) travel as [`anyhow::Error`](crate::anyhow), re-exported by `wernyx`. The library does not know their types: it only logs them and translates them into a response. The adapter propagates them with `?`; no custom error types or new `ApplicationError` variants are created for them.

The core decides the response without the application's involvement:

| Cause in the error chain | Response | Log |
|---|---|---|
| PostgreSQL unavailable: pool exhausted or closed, connection impossible or lost, server shutting down or without free connections (`57P01`–`57P03`, `53300`) | `503 service_unavailable`: the client may retry | `warn` "PostgreSQL unavailable" |
| Anything else | `500 internal_error` | `error` "Internal error", with a backtrace if one was captured |

[`database::is_unavailable`](crate::database::is_unavailable) performs that classification and walks the cause chain, so it works even if the error arrives wrapped in `.context(…)`, in `ApplicationError::Internal` or in [`TransactionError`](crate::database::TransactionError). A non-HTTP adapter (a queue, a cron job) can use it to decide whether to retry.

Logs show the cause chain **without row data**: for PostgreSQL errors, severity, message, SQLSTATE, constraint, table and column are kept, but not `DETAIL` or `HINT`, which include values (`Key (email)=(ana@example.com) already exists`). For data errors (class `22`) the message is also omitted, because it quotes the rejected value. Do not log `{error:#}` or `{error:?}` of an `anyhow::Error` that may contain a PostgreSQL error yourself: return it and let the boundary log it.

### Knowing where it happened

An `unwrap` points to the line because the panic happens there. With `?` the error goes up to the boundary, but `anyhow` can store where it was created:

1. **Backtrace.** `anyhow` captures one when the `anyhow::Error` is created, that is, at the `?` in the adapter that converted the PostgreSQL or network error. It is enabled at startup with `RUST_LIB_BACKTRACE=1` (errors only) or `RUST_BACKTRACE=1` (panics too); without them nothing is captured and it costs nothing. The "Internal error" log then adds the `backtrace` field. `503`s do not include it: they are not a code failure.
2. **File and line in release.** The `release` profile does not include debug information, so the backtrace only shows function names, which are usually enough. For file and line, add `[profile.release] debug = "line-tables-only"` to the application's `Cargo.toml`. It does not change speed, but it does change size: in the reference application, with all features, the binary grows from 21 MB to 95 MB (from 7 to 24 MB compressed), which matters for the Lambda package and container images. It can be enabled only for a diagnostic deployment with `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only`, without changing `Cargo.toml`.
3. **Context.** `.context("creating the order")` in the adapter adds a readable link to the chain, useful when the same query is used from several places. The text is fixed: no received values or IDs.
4. **Correlation.** Each log of a request carries the span with the route, the method and the `request_id`, which is also returned in the `x-request-id` header.

Business outcomes (`NotFound`, `Conflict`…) are not technical errors: they do not create an `anyhow::Error` or capture a backtrace.

## Startup errors

[`run`](crate::run) returns [`wernyx::Error`](crate::Error), which `main` can return as is (`async fn main() -> Result<(), wernyx::Error>`). Its `Debug`, which Rust prints when exiting with an error, shows the message, the sanitized cause chain and the backtrace if one was captured.

| Variant | What to do |
|---|---|
| `Configuration(ConfigError)` | Fix the variable; [`ConfigError::setting`](crate::ConfigError::setting) says which one. The message never includes the value. |
| `DatabaseUnavailable` | PostgreSQL did not respond when checking the connection: it may be temporary. |
| `AuthenticationUnavailable` | The token issuer did not respond or its JWKS has no keys for the configuration. |
| `Application` | The application's own error: `build_app` returned it, or `main` wrapped it (`.map_err(wernyx::Error::Application)`, e.g. when reading secrets). |
| `Runtime` | The port could not be opened, the signals could not be installed or Lambda could not be served. |

The enum is `#[non_exhaustive]`: a `match` needs a `_` arm. If `build_app` returns a library error with `?` (for example, from `auth_service`), `run` keeps its variant.
