//! Explicit transactions for persistence adapters.
//!
//! Use only when an atomic operation does not fit in a single SQL statement (see
//! [`crate::guides::transactions`]). Use cases never receive the transaction.

use std::{future::Future, pin::Pin, time::Duration};

use deadpool_postgres::{Pool, Transaction};
use tokio_postgres::{IsolationLevel, error::SqlState};

/// Future returned by a transaction body; build it with `Box::pin(async move { .. })`.
pub type TransactionFuture<'t, T> = Pin<Box<dyn Future<Output = anyhow::Result<T>> + Send + 't>>;

/// Isolation level, always explicit: it does not depend on the server default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Isolation {
    /// Recommended default. It does not prevent read → check → write races: use a conditional
    /// `UPDATE ... WHERE` or `SELECT ... FOR UPDATE`.
    ReadCommitted,
    RepeatableRead,
    /// Detects any concurrency anomaly; conflicts are retried.
    Serializable,
}

impl From<Isolation> for IsolationLevel {
    fn from(isolation: Isolation) -> Self {
        match isolation {
            Isolation::ReadCommitted => Self::ReadCommitted,
            Isolation::RepeatableRead => Self::RepeatableRead,
            Isolation::Serializable => Self::Serializable,
        }
    }
}

/// Total attempts on serialization failures or deadlocks.
pub const MAX_TRANSACTION_ATTEMPTS: u32 = 3;

/// Error of [`transaction`].
///
/// With `?` it converts into `anyhow::Error` without losing the cause chain, so
/// [`super::is_unavailable`] and the HTTP boundary still recognize an unavailable PostgreSQL.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TransactionError {
    /// Serialization conflicts or deadlocks persisted through all
    /// [`MAX_TRANSACTION_ATTEMPTS`] attempts. Usually indicates high contention on the same
    /// rows; the adapter may translate it into a domain result.
    #[error("concurrency conflict after {attempts} attempts")]
    RetriesExhausted {
        attempts: u32,
        #[source]
        source: anyhow::Error,
    },
    /// Any other error: from the body, the connection or the `COMMIT`.
    ///
    /// Not `transparent`: this way the original error stays in the cause chain and can be
    /// found with `downcast_ref` (e.g. the `PoolError` that [`super::is_unavailable`]
    /// recognizes or the `tokio_postgres::Error` of a constraint).
    #[error("the transaction failed")]
    Failed(#[source] anyhow::Error),
}

/// Runs `body` in a transaction with the given isolation.
///
/// - `Ok` commits; `Err` (including an intermediate `?`) rolls back. If the future is
///   cancelled or panics, the transaction is rolled back before the connection is reused.
/// - Serialization failures (`40001`) and deadlocks (`40P01`), in the body or in the
///   `COMMIT`, retry the whole transaction up to [`MAX_TRANSACTION_ATTEMPTS`] times; if
///   they persist, it returns [`TransactionError::RetriesExhausted`].
///   For this reason `body` may run several times: it must contain only SQL, never
///   external effects (HTTP, email, queues).
/// - `input` reaches the body as `&I`: pass the references to the input data there
///   (`&NewProduct`, a tuple...). Capturing references directly in the closure does not
///   compile with this signature.
///
/// ```rust,no_run
/// # use deadpool_postgres::Pool;
/// # use uuid::Uuid;
/// use wernyx::database::{Isolation, transaction};
///
/// # async fn example(pool: &Pool, owner: Uuid, names: &[String]) -> anyhow::Result<u64> {
/// transaction(pool, Isolation::ReadCommitted, &(owner, names), |tx, (owner, names)| {
///     Box::pin(async move {
///         let mut inserted = 0;
///         for name in names.iter() {
///             inserted += tx
///                 .execute("INSERT INTO tags (owner_id, name) VALUES ($1, $2)", &[owner, name])
///                 .await?;
///         }
///         Ok(inserted)
///     })
/// })
/// .await
/// .map_err(Into::into)
/// # }
/// ```
pub async fn transaction<I, T, F>(
    pool: &Pool,
    isolation: Isolation,
    input: &I,
    mut body: F,
) -> Result<T, TransactionError>
where
    I: Sync + ?Sized,
    F: for<'t> FnMut(&'t Transaction<'t>, &'t I) -> TransactionFuture<'t, T>,
{
    let failed = |error: anyhow::Error| TransactionError::Failed(error);
    let mut client = pool.get().await.map_err(|error| failed(error.into()))?;
    let mut attempt = 1;
    loop {
        let tx = client
            .build_transaction()
            .isolation_level(isolation.into())
            .start()
            .await
            .map_err(|error| failed(error.into()))?;
        let error = match body(&tx, input).await {
            Ok(value) => match tx.commit().await {
                Ok(()) => return Ok(value),
                // A failed COMMIT already closed the transaction on the server.
                Err(error) => anyhow::Error::from(error),
            },
            Err(error) => {
                if let Err(rollback) = tx.rollback().await {
                    // Keep the original error; the rollback error is only logged.
                    tracing::warn!(error = %rollback, "Unable to roll back the transaction");
                }
                error
            }
        };
        match retryable_state(&error) {
            Some(state) if attempt < MAX_TRANSACTION_ATTEMPTS => {
                tracing::warn!(
                    sqlstate = state.code(),
                    attempt,
                    "Concurrency conflict; retrying the transaction"
                );
                tokio::time::sleep(Duration::from_millis(10 * u64::from(attempt))).await;
                attempt += 1;
            }
            Some(_) => {
                return Err(TransactionError::RetriesExhausted {
                    attempts: attempt,
                    source: error,
                });
            }
            None => return Err(failed(error)),
        }
    }
}

fn retryable_state(error: &anyhow::Error) -> Option<&SqlState> {
    error
        .chain()
        .find_map(|cause| cause.downcast_ref::<tokio_postgres::Error>())
        .and_then(tokio_postgres::Error::code)
        .filter(|state| {
            **state == SqlState::T_R_SERIALIZATION_FAILURE
                || **state == SqlState::T_R_DEADLOCK_DETECTED
        })
}
