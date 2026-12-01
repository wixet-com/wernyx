//! Métrica de las llamadas a tools, que las métricas HTTP no distinguen: todas son
//! `POST /mcp` con `200`. Sigue las convenciones semánticas de OpenTelemetry para MCP.

use std::time::Instant;

use axum::http::StatusCode;
use opentelemetry::{
    KeyValue,
    metrics::{Histogram, Meter},
};

/// Resultado de una llamada: lista cerrada para `error.type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Ok,
    InvalidArguments,
    ValidationError,
    NotFound,
    Forbidden,
    Conflict,
    InvalidCursor,
    ServiceUnavailable,
    InternalError,
}

impl Outcome {
    pub fn from_status(status: StatusCode) -> Self {
        match status {
            StatusCode::NOT_FOUND => Self::NotFound,
            StatusCode::FORBIDDEN => Self::Forbidden,
            StatusCode::CONFLICT => Self::Conflict,
            StatusCode::BAD_REQUEST => Self::InvalidCursor,
            StatusCode::SERVICE_UNAVAILABLE => Self::ServiceUnavailable,
            StatusCode::UNPROCESSABLE_ENTITY => Self::ValidationError,
            _ => Self::InternalError,
        }
    }

    /// `None` si terminó bien: `error.type` solo se añade a los fallos.
    fn error_type(self) -> Option<&'static str> {
        Some(match self {
            Self::Ok => return None,
            Self::InvalidArguments => "invalid_arguments",
            Self::ValidationError => "validation_error",
            Self::NotFound => "not_found",
            Self::Forbidden => "forbidden",
            Self::Conflict => "conflict",
            Self::InvalidCursor => "invalid_cursor",
            Self::ServiceUnavailable => "service_unavailable",
            Self::InternalError => "internal_error",
        })
    }
}

#[derive(Clone)]
pub(crate) struct McpMetrics {
    duration: Histogram<f64>,
}

impl McpMetrics {
    pub fn new(meter: &Meter) -> Self {
        Self {
            duration: meter
                .f64_histogram("mcp.server.operation.duration")
                .with_unit("s")
                .with_description("Duración de las llamadas a tools MCP")
                .with_boundaries(crate::metrics::DURATION_BOUNDARIES.to_vec())
                .build(),
        }
    }

    /// `tool` es el nombre registrado de la tool, nunca el recibido.
    pub fn tool_called(&self, tool: &str, outcome: Outcome, started: Instant) {
        let mut attributes = vec![
            KeyValue::new("mcp.method.name", "tools/call"),
            KeyValue::new("gen_ai.tool.name", tool.to_owned()),
        ];
        if let Some(error) = outcome.error_type() {
            attributes.push(KeyValue::new("error.type", error));
        }
        self.duration
            .record(started.elapsed().as_secs_f64(), &attributes);
    }
}
