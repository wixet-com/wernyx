//! Metric for tool calls, which the HTTP metrics do not distinguish: they are all
//! `POST /mcp` with `200`. Follows the OpenTelemetry semantic conventions for MCP.

use std::time::Instant;

use axum::http::StatusCode;
use opentelemetry::{
    KeyValue,
    metrics::{Histogram, Meter},
};

/// Outcome of a call: closed list for `error.type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Ok,
    InvalidArguments,
    ValidationError,
    NotFound,
    Forbidden,
    InsufficientScope,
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

    /// `None` if it finished successfully: `error.type` is only added to failures.
    pub fn error_type(self) -> Option<&'static str> {
        Some(match self {
            Self::Ok => return None,
            Self::InvalidArguments => "invalid_arguments",
            Self::ValidationError => "validation_error",
            Self::NotFound => "not_found",
            Self::Forbidden => "forbidden",
            Self::InsufficientScope => "insufficient_scope",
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
                .with_description("Duration of MCP tool calls")
                .with_boundaries(crate::metrics::DURATION_BOUNDARIES.to_vec())
                .build(),
        }
    }

    /// `tool` is the registered name of the tool, never the received one.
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
