# Atomicity and transactions

A use case operation that must be applied in full or not at all is **a single repository method**. The use case does not open, receive or commit transactions; atomicity is the responsibility of the persistence adapter.

## Decision order

Choose the first option that solves the operation:

1. **A single SQL statement.** It is atomic by itself and Cornucopia validates it against the schema:
   - Several writes in CTEs: `WITH a AS (DELETE ...) DELETE ...`, `WITH p AS (INSERT ... RETURNING id) INSERT ... SELECT`.
   - Multi-row inserts with arrays: `INSERT ... SELECT * FROM unnest(:names::text[])`.
   - Rules that depend on the current state as a condition: `UPDATE stock SET qty = qty - :n WHERE id = :id AND qty >= :n RETURNING qty`.
2. **An explicit transaction in the adapter** with [`database::transaction`](crate::database::transaction), when the operation needs several statements that cannot be expressed as one: for example, the adapter iterates over rows and chooses between different queries depending on what it read.
3. **If the use case needs to decide with business logic between writes**, stop and agree on the design. Do not pass the transaction to the application layer or create an ad hoc transactional port.

Data-modifying CTEs share a snapshot: a sub-`DELETE` does not see the rows inserted by another CTE in the same statement. FKs with `ON DELETE RESTRICT`/`NO ACTION` are checked at the end of the whole statement, so deleting children and parent in a CTE is valid. Test these assumptions against PostgreSQL; do not take them for granted.

## Typed outcomes

When an SQL condition may not hold for business reasons, the repository returns a domain enum instead of a generic error:

```rust,ignore
pub enum ReserveOutcome { Reserved { remaining: u32 }, InsufficientStock }
```

The use case interprets the outcome and decides the response. Expected constraint violations (for example, uniqueness `23505`) are translated in the adapter into outcomes of this kind; other PostgreSQL errors remain internal.

## Concurrency

A transaction alone does not prevent *read → check → write* races. With `ReadCommitted`, two requests can read the same stock and sell the same unit twice. Options, from most to least preferred:

- A conditional `UPDATE` that checks and writes in the same statement.
- `SELECT ... FOR UPDATE` inside the transaction before checking.
- `Isolation::Serializable`: PostgreSQL detects the anomaly and the helper retries the transaction.

## `database::transaction`

```rust,ignore
use wx_api::database::{Isolation, transaction};

async fn create_with_tags(&self, owner: Uuid, item: &NewItem) -> anyhow::Result<Uuid> {
    let id = transaction(&self.pool, Isolation::ReadCommitted, &(owner, item), |tx, (owner, item)| {
        Box::pin(async move {
            let id = queries::items::insert().bind(tx, owner, &item.name).one().await?;
            for tag in &item.tags {
                queries::items::insert_tag().bind(tx, &id, tag).await?;
            }
            Ok(id)
        })
    })
    .await?;
    Ok(id)
}
```

`transaction` returns [`TransactionError`](crate::database::TransactionError): `RetriesExhausted { attempts, source }` if concurrency conflicts persisted in every attempt, or `Failed(error)` with any other error. With `?` it converts into `anyhow::Error` without losing the cause chain, so [`violated_constraint`](crate::database::violated_constraint), [`is_unavailable`](crate::database::is_unavailable) and the boundary's `503` keep working. An adapter that wants to treat contention as a domain outcome (for example, "try again later" with `Conflict`) does a `match` on `RetriesExhausted`; everything else, `?`.

Contract:

| Situation | Behaviour |
|---|---|
| The body returns `Ok` | `COMMIT` |
| The body returns `Err`, including an intermediate `?` | Explicit `ROLLBACK` and the original error is returned |
| Panic or cancellation of the future (for example, due to the request timeout) | The transaction is rolled back before the connection is reused |
| Serialization failure `40001` or deadlock `40P01`, in the body or in the `COMMIT` | Retries the whole transaction, up to `MAX_TRANSACTION_ATTEMPTS` (3) attempts, with a short wait; each retry is logged as `WARN`. If the last one fails: `TransactionError::RetriesExhausted` |
| Any other error | No retry: `TransactionError::Failed` |

Usage rules:

- **The body may run several times.** Only SQL goes inside: never HTTP calls, emails, queues or other external effects.
- **Pass data through `input`.** The body receives `&I`; use a reference or a tuple of references (`&(owner, item)`). Capturing references directly in the closure does not compile with this signature, and cloning on each attempt is not necessary.
- **Always set the isolation level.** `ReadCommitted` unless the operation needs another; document the reason when `Serializable` is used.
- Every statement uses `tx`, never another client from the pool: a second connection is outside the transaction.
- Keep the transaction short: no waits or long CPU work with the transaction open.

## What not to do

- Pass `Transaction`, `Client` or `Pool` to `domain/` or `application/`.
- Call `pool.get()` several times in an operation that must be atomic.
- Open a transaction that spans repositories of several modules, or write from one module into another's tables. Each module writes only its own tables; an operation that crosses modules is composed of atomic steps from each one, idempotent so it can be repeated if it fails halfway (see "Between modules" in `guides::application_structure`).
- Check a rule in Rust between two repository calls and write afterwards.

## Testing

- Use cases: fake repositories that return each typed outcome.
- Adapter, against PostgreSQL in an isolated schema: cause a failure in the last write (for example, with a temporary trigger that raises an exception) and check that no earlier write remains. A test that only covers the happy path does not prove atomicity.
