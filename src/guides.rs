//! Guides for configuring and integrating `wx-api`.

/// Runtime configuration and authentication provider setup.
#[doc = include_str!("../docs/configuration.md")]
pub mod configuration {}

/// Components declared in `main` and received by `build_app`, checked at compile time.
#[doc = include_str!("../docs/components.md")]
pub mod components {}

/// Authentication, identity, and provider behavior.
#[doc = include_str!("../docs/authentication.md")]
pub mod authentication {}

/// Signed keyset pagination contracts and configuration.
#[doc = include_str!("../docs/pagination.md")]
pub mod pagination {}

/// Atomic operations: single statements first, explicit transactions in adapters.
#[doc = include_str!("../docs/transactions.md")]
pub mod transactions {}

/// Errors: which `ApplicationError` variant to use, conflicts, technical and startup errors.
#[doc = include_str!("../docs/errors.md")]
pub mod errors {}

/// OpenTelemetry metrics: activation, core instruments and application metrics.
#[doc = include_str!("../docs/metrics.md")]
pub mod metrics {}

/// How metrics travel to the backend: OTLP vs CloudWatch EMF, Lambda, cost and performance.
#[doc = include_str!("../docs/metrics-export.md")]
pub mod metrics_export {}

/// OpenTelemetry traces: enabling them, what the core exports, context propagation and
/// application spans.
#[doc = include_str!("../docs/traces.md")]
pub mod traces {}

/// Recommended application structure and composition.
#[doc = include_str!("../docs/application-structure.md")]
#[doc = "\n## Complete example\n\n```rust,no_run"]
#[doc = include_str!("../examples/minimal.rs")]
#[doc = "```"]
pub mod application_structure {}

/// MCP server: threat model, tool design, authorization server setup and testing.
#[doc = include_str!("../docs/mcp.md")]
pub mod mcp {}
