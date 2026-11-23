//! Endpoints de salud para orquestadores y balanceadores.
//!
//! - `GET /health`: liveness. Responde mientras el proceso atiende peticiones; no consulta
//!   dependencias, para que una caída de PostgreSQL no provoque reinicios en cascada.
//! - `GET /health/ready`: readiness. Comprueba PostgreSQL con un límite corto si se declaró
//!   [`crate::components::Database`]; sin dependencias, responde `200`.
//!
//! Son públicos, quedan fuera de OpenAPI y no generan trazas por petición para no llenar
//! los logs con sondas periódicas.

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
                "Readiness: PostgreSQL no disponible"
            );
            unavailable()
        }
        Err(_) => {
            tracing::warn!("Readiness: PostgreSQL no respondió a tiempo");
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
