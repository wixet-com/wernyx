//! Contract of `wx_api::database::transaction` against real PostgreSQL.
//! TEST_DATABASE_URL=postgres://... cargo test -p wx-api postgres_transaction -- --ignored

use std::{
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use anyhow::{Context, ensure};
use deadpool_postgres::{Manager, Pool};
use tokio::sync::Barrier;
use tokio_postgres::{NoTls, error::SqlState};
use wx_api::database::{Isolation, MAX_TRANSACTION_ATTEMPTS, TransactionError, transaction};

/// Raises an error with the given SQLSTATE without depending on concurrency.
const RAISE_SERIALIZATION_FAILURE: &str =
    "DO $$ BEGIN RAISE EXCEPTION 'conflicto simulado' USING ERRCODE = '40001'; END $$";

async fn count(pool: &Pool) -> anyhow::Result<i64> {
    Ok(pool
        .get()
        .await?
        .query_one("SELECT count(*) FROM items", &[])
        .await?
        .get(0))
}

fn sql_state(error: &TransactionError) -> Option<&SqlState> {
    let (TransactionError::RetriesExhausted { source: error, .. }
    | TransactionError::Failed(error)) = error
    else {
        return None;
    };
    error
        .chain()
        .find_map(|cause| cause.downcast_ref::<tokio_postgres::Error>())
        .and_then(tokio_postgres::Error::code)
}

async fn commits_on_ok_and_rolls_back_on_error(pool: &Pool) -> anyhow::Result<()> {
    let names = ["a".to_owned(), "b".to_owned()];
    let inserted = transaction(pool, Isolation::ReadCommitted, &names[..], |tx, names| {
        Box::pin(async move {
            let mut inserted = 0;
            for name in names {
                inserted += tx
                    .execute("INSERT INTO items (name) VALUES ($1)", &[name])
                    .await?;
            }
            Ok(inserted)
        })
    })
    .await?;
    ensure!(inserted == 2 && count(pool).await? == 2, "Did not commit");

    let result: Result<(), TransactionError> =
        transaction(pool, Isolation::ReadCommitted, "c", |tx, name| {
            Box::pin(async move {
                tx.execute("INSERT INTO items (name) VALUES ($1)", &[&name])
                    .await?;
                anyhow::bail!("rule broken after the first write")
            })
        })
        .await;
    ensure!(result.is_err(), "Should have propagated the error");
    ensure!(
        count(pool).await? == 2,
        "The first write was not rolled back"
    );
    Ok(())
}

async fn applies_requested_isolation(pool: &Pool) -> anyhow::Result<()> {
    for (isolation, expected) in [
        (Isolation::ReadCommitted, "read committed"),
        (Isolation::RepeatableRead, "repeatable read"),
        (Isolation::Serializable, "serializable"),
    ] {
        let level: String = transaction(pool, isolation, &(), |tx, ()| {
            Box::pin(async move {
                Ok(tx
                    .query_one("SHOW transaction_isolation", &[])
                    .await?
                    .get(0))
            })
        })
        .await?;
        ensure!(level == expected, "{isolation:?} applied {level}");
    }
    Ok(())
}

async fn retries_transient_conflicts_and_gives_up_after_limit(pool: &Pool) -> anyhow::Result<()> {
    let attempts = AtomicU32::new(0);
    transaction(pool, Isolation::Serializable, &attempts, |tx, attempts| {
        Box::pin(async move {
            tx.execute("INSERT INTO items (name) VALUES ('reintento')", &[])
                .await?;
            if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                tx.batch_execute(RAISE_SERIALIZATION_FAILURE).await?;
            }
            Ok(())
        })
    })
    .await?;
    ensure!(
        attempts.load(Ordering::SeqCst) == 2,
        "Should have retried once"
    );
    let rows: i64 = pool
        .get()
        .await?
        .query_one("SELECT count(*) FROM items WHERE name = 'reintento'", &[])
        .await?
        .get(0);
    ensure!(rows == 1, "The failed attempt left {rows} rows");

    let attempts = AtomicU32::new(0);
    let error = transaction(pool, Isolation::Serializable, &attempts, |tx, attempts| {
        Box::pin(async move {
            attempts.fetch_add(1, Ordering::SeqCst);
            tx.batch_execute(RAISE_SERIALIZATION_FAILURE).await?;
            Ok(())
        })
    })
    .await
    .unwrap_err();
    ensure!(attempts.load(Ordering::SeqCst) == MAX_TRANSACTION_ATTEMPTS);
    ensure!(
        matches!(error, TransactionError::RetriesExhausted { attempts, .. } if attempts == MAX_TRANSACTION_ATTEMPTS),
        "Should have reported exhausted retries: {error:?}"
    );
    ensure!(sql_state(&error) == Some(&SqlState::T_R_SERIALIZATION_FAILURE));
    Ok(())
}

async fn does_not_retry_other_errors(pool: &Pool) -> anyhow::Result<()> {
    let attempts = AtomicU32::new(0);
    let error = transaction(pool, Isolation::Serializable, &attempts, |tx, attempts| {
        Box::pin(async move {
            attempts.fetch_add(1, Ordering::SeqCst);
            // `name` is UNIQUE: the second insert violates the constraint.
            tx.batch_execute(
                "INSERT INTO items (name) VALUES ('private-value'), ('private-value')",
            )
            .await?;
            Ok(())
        })
    })
    .await
    .unwrap_err();
    ensure!(
        attempts.load(Ordering::SeqCst) == 1,
        "Should not have retried"
    );
    ensure!(
        matches!(error, TransactionError::Failed(_)),
        "It was not a retryable conflict: {error:?}"
    );
    ensure!(sql_state(&error) == Some(&SqlState::UNIQUE_VIOLATION));

    // PostgreSQL's DETAIL includes the row values (`Key (name)=(private-value)`): the wx_api
    // description keeps the SQLSTATE and constraint, but never the value.
    let TransactionError::Failed(source) = error else {
        unreachable!()
    };
    let described = format!("{:?}", wx_api::Error::Application(source));
    ensure!(
        described.contains("23505") && described.contains("items_name_key"),
        "Should have kept SQLSTATE and constraint: {described}"
    );
    ensure!(
        !described.contains("private-value") && !described.contains("DETAIL"),
        "Should not have included row values: {described}"
    );
    Ok(())
}

/// Two SERIALIZABLE transactions read the same counter and increment it: without a retry an
/// update would be lost.
async fn real_concurrent_conflict_is_retried(pool: &Pool) -> anyhow::Result<()> {
    pool.get()
        .await?
        .batch_execute("INSERT INTO counters (id, value) VALUES (1, 0)")
        .await?;
    let barrier = Barrier::new(2);
    let attempts = AtomicU32::new(0);
    let shared = (&barrier, &attempts);
    let increment = || {
        transaction(
            pool,
            Isolation::Serializable,
            &shared,
            |tx, (barrier, attempts)| {
                Box::pin(async move {
                    let first = attempts.fetch_add(1, Ordering::SeqCst) < 2;
                    let value: i32 = tx
                        .query_one("SELECT value FROM counters WHERE id = 1", &[])
                        .await?
                        .get(0);
                    if first {
                        // Both read before either writes.
                        barrier.wait().await;
                    }
                    tx.execute(
                        "UPDATE counters SET value = $1 WHERE id = 1",
                        &[&(value + 1)],
                    )
                    .await?;
                    Ok(())
                })
            },
        )
    };
    let (first, second) = tokio::join!(increment(), increment());
    first?;
    second?;
    let value: i32 = pool
        .get()
        .await?
        .query_one("SELECT value FROM counters WHERE id = 1", &[])
        .await?
        .get(0);
    ensure!(value == 2, "Lost update: {value}");
    ensure!(attempts.load(Ordering::SeqCst) == 3, "Expected a retry");
    Ok(())
}

/// With a single-connection pool, a cancelled transaction cannot stay open or leak its writes
/// into the next request.
async fn cancelled_transaction_is_rolled_back_before_reuse(pool: &Pool) -> anyhow::Result<()> {
    let before = count(pool).await?;
    let cancelled = tokio::time::timeout(
        Duration::from_millis(200),
        transaction(pool, Isolation::ReadCommitted, &(), |tx, ()| {
            Box::pin(async move {
                tx.execute("INSERT INTO items (name) VALUES ('cancelada')", &[])
                    .await?;
                std::future::pending::<()>().await;
                Ok(())
            })
        }),
    )
    .await;
    ensure!(cancelled.is_err(), "Should have been cancelled");
    let client = pool.get().await?;
    let in_transaction: bool = client
        .query_one("SELECT pg_current_xact_id_if_assigned() IS NOT NULL", &[])
        .await?
        .get(0);
    ensure!(
        !in_transaction,
        "The connection went back to the pool with the transaction open"
    );
    drop(client);
    ensure!(
        count(pool).await? == before,
        "The cancelled write persisted"
    );
    Ok(())
}

async fn exercise(pool: &Pool) -> anyhow::Result<()> {
    commits_on_ok_and_rolls_back_on_error(pool).await?;
    applies_requested_isolation(pool).await?;
    retries_transient_conflicts_and_gives_up_after_limit(pool).await?;
    does_not_retry_other_errors(pool).await?;
    real_concurrent_conflict_is_retried(pool).await?;
    Ok(())
}

async fn isolated_pool(url: &str, schema: &str, max_size: usize) -> anyhow::Result<Pool> {
    let mut config: tokio_postgres::Config = url.parse()?;
    config.options(format!("-c search_path={schema}"));
    Ok(Pool::builder(Manager::new(config, NoTls))
        .max_size(max_size)
        .build()?)
}

#[tokio::test]
#[ignore = "Requires TEST_DATABASE_URL of PostgreSQL 18 and the CREATE SCHEMA privilege"]
async fn postgres_transaction_contract() -> anyhow::Result<()> {
    let url = std::env::var("TEST_DATABASE_URL").context("Set TEST_DATABASE_URL")?;
    let (admin, connection) = tokio_postgres::connect(&url, NoTls).await?;
    let task = tokio::spawn(connection);
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let schema = format!("transaction_test_{unique}");
    admin
        .batch_execute(&format!(
            "CREATE SCHEMA {schema};
             CREATE TABLE {schema}.items (name TEXT NOT NULL UNIQUE);
             CREATE TABLE {schema}.counters (id INT PRIMARY KEY, value INT NOT NULL);"
        ))
        .await?;
    let result = async {
        let pool = isolated_pool(&url, &schema, 4).await?;
        let shared = exercise(&pool).await;
        pool.close();
        shared?;
        let single = isolated_pool(&url, &schema, 1).await?;
        let cancelled = cancelled_transaction_is_rolled_back_before_reuse(&single).await;
        single.close();
        cancelled
    }
    .await;
    let cleanup = admin
        .batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .await;
    drop(admin);
    task.await??;
    cleanup?;
    result
}
