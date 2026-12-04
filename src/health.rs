//! Health endpoints for orchestrators and load balancers.
//!
//! - `GET /health`: liveness. Responds while the process serves requests; it does not query
//!   dependencies, so a PostgreSQL outage does not trigger cascading restarts.
//! - `GET /health/ready`: readiness. Checks PostgreSQL with a short limit if
//!   [`crate::components::Database`] was declared; with no dependencies, it responds `200`.
//!
//! They are public, excluded from OpenAPI, and do not generate per-request traces so as not
//! to fill the logs with periodic probes.

use std::time::Duration;

use axum::{Json, Router, extract::State, http::StatusCode, routing::get};
use deadpool_postgres::Pool;
use serde::Serialize;

const READINESS_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Serialize)]
struct HealthStatus {
    status: &'static str,
}

pub(crate) fn liveness_router() -> Router {
    Router::new().route("/health", get(liveness))
}

pub(crate) fn readiness_router(pool: Option<Pool>) -> Router {
    Router::new()
        .route("/health/ready", get(readiness))
        .with_state(pool)
}

async fn liveness() -> Json<HealthStatus> {
    Json(HealthStatus { status: "ok" })
}

async fn readiness(State(pool): State<Option<Pool>>) -> (StatusCode, Json<HealthStatus>) {
    let Some(pool) = pool else {
        return (StatusCode::OK, Json(HealthStatus { status: "ok" }));
    };
    match tokio::time::timeout(READINESS_TIMEOUT, crate::database::check_connection(&pool)).await {
        Ok(Ok(())) => (StatusCode::OK, Json(HealthStatus { status: "ok" })),
        Ok(Err(error)) => {
            tracing::warn!(
                error = crate::error::describe_chain(&error),
                "Readiness: PostgreSQL unavailable"
            );
            unavailable()
        }
        Err(_) => {
            tracing::warn!("Readiness: PostgreSQL did not respond in time");
            unavailable()
        }
    }
}

fn unavailable() -> (StatusCode, Json<HealthStatus>) {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(HealthStatus {
            status: "unavailable",
        }),
    )
}
