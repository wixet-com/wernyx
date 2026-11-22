//! Transacciones explícitas para adaptadores de persistencia.
//!
//! Usar solo cuando una operación atómica no cabe en una sentencia SQL (ver
//! [`crate::guides::transactions`]). Los casos de uso nunca reciben la transacción.

use std::{future::Future, pin::Pin, time::Duration};

use deadpool_postgres::{Pool, Transaction};
use tokio_postgres::{IsolationLevel, error::SqlState};

/// Futuro devuelto por el cuerpo de una transacción; se construye con `Box::pin(async move { .. })`.
pub type TransactionFuture<'t, T> = Pin<Box<dyn Future<Output = anyhow::Result<T>> + Send + 't>>;

/// Nivel de aislamiento, siempre explícito: no depende del valor por defecto del servidor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Isolation {
    /// Valor recomendado por defecto. No evita carreras de leer → comprobar → escribir:
    /// usar `UPDATE ... WHERE` condicional o `SELECT ... FOR UPDATE`.
    ReadCommitted,
    RepeatableRead,
    /// Detecta cualquier anomalía de concurrencia; los conflictos se reintentan.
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

/// Intentos totales ante fallos de serialización o deadlocks.
pub const MAX_TRANSACTION_ATTEMPTS: u32 = 3;

/// Ejecuta `body` en una transacción con el aislamiento indicado.
///
/// - `Ok` confirma; `Err` (incluido un `?` intermedio) deshace. Si el futuro se cancela
///   o hay un pánico, la transacción se deshace antes de reutilizar la conexión.
/// - Los fallos de serialización (`40001`) y deadlocks (`40P01`), en el cuerpo o en el
///   `COMMIT`, repiten la transacción completa hasta [`MAX_TRANSACTION_ATTEMPTS`] veces.
///   Por eso `body` puede ejecutarse varias veces: dentro solo debe haber SQL, nunca
///   efectos externos (HTTP, correo, colas).
/// - `input` llega al cuerpo como `&I`: pasar ahí las referencias a los datos de entrada
///   (`&NewProduct`, una tupla...). Capturar referencias directamente en el closure no
///   compila con esta firma.
///
/// ```rust,no_run
/// # use deadpool_postgres::Pool;
/// # use uuid::Uuid;
/// use wx_api::database::{Isolation, transaction};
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
/// # }
/// ```
pub async fn transaction<I, T, F>(
    pool: &Pool,
    isolation: Isolation,
    input: &I,
    mut body: F,
) -> anyhow::Result<T>
where
    I: Sync + ?Sized,
    F: for<'t> FnMut(&'t Transaction<'t>, &'t I) -> TransactionFuture<'t, T>,
{
    let mut client = pool.get().await?;
    let mut attempt = 1;
    loop {
        let tx = client
            .build_transaction()
            .isolation_level(isolation.into())
            .start()
            .await?;
        let error = match body(&tx, input).await {
            Ok(value) => match tx.commit().await {
                Ok(()) => return Ok(value),
                // Un COMMIT fallido ya cerró la transacción en el servidor.
                Err(error) => anyhow::Error::from(error),
            },
            Err(error) => {
                if let Err(rollback) = tx.rollback().await {
                    // Conservar el error original; el de rollback solo se registra.
                    tracing::warn!(error = %rollback, "No se pudo deshacer la transacción");
                }
                error
            }
        };
        match retryable_state(&error) {
            Some(state) if attempt < MAX_TRANSACTION_ATTEMPTS => {
                tracing::warn!(
                    sqlstate = state.code(),
                    attempt,
                    "Conflicto de concurrencia; se repite la transacción"
                );
                tokio::time::sleep(Duration::from_millis(10 * u64::from(attempt))).await;
                attempt += 1;
            }
            _ => return Err(error),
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
