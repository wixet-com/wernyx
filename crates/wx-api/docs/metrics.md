# OpenTelemetry metrics

The core always depends on the OpenTelemetry **API** and records HTTP and PostgreSQL pool metrics. Without an installed provider, the instruments do nothing. The `otel` feature adds the SDK and two exporters, OTLP and CloudWatch EMF; [`run`](crate::run) configures the selected one and installs it as the global provider. Application metrics do not change with the exporter: it is selected by configuration only.

## Activation

Build with `--features otel` and set:

| Variable | Use |
|---|---|
| `OTEL_SERVICE_NAME` | Required with `otel`; without it, startup fails instead of publishing `unknown_service`. With EMF it is also the CloudWatch namespace (up to 255 printable ASCII characters) |
| `OTEL_METRICS_EXPORTER` | `otlp` (default) or `emf`; see [`guides::metrics_export`](crate::guides::metrics_export). Any other value or a list stops startup |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | OTLP only. Base URL of the OTLP/HTTP collector; `http://localhost:4318` by default. `/v1/metrics` is appended |
| `OTEL_EXPORTER_OTLP_METRICS_ENDPOINT` | OTLP only. Full URL for metrics, if it differs from the base |
| `OTEL_EXPORTER_OTLP_HEADERS` | OTLP only. Backend headers, e.g. API keys. Not logged |
| `OTEL_EXPORTER_OTLP_TIMEOUT` | OTLP only. Maximum time per export, in milliseconds |
| `OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE` | OTLP only. `cumulative` (default) or `delta`; see [`guides::metrics_export`](crate::guides::metrics_export). EMF always uses `delta` |
| `OTEL_METRIC_EXPORT_INTERVAL` | Export interval in milliseconds; 60 000 by default |
| `OTEL_RESOURCE_ATTRIBUTES` | Resource attributes, e.g. `service.version=1.4.0,deployment.environment.name=prod`. Values declared here take precedence over the attributes the core adds |
| `OTEL_SDK_DISABLED` | `true` disables metrics, and traces too, without rebuilding; only `true` or `false` are accepted |

Traces are enabled separately, with `OTEL_TRACES_EXPORTER`; see [`guides::traces`](crate::guides::traces).

Export errors do not stop the API: the SDK logs them through `tracing` (target `opentelemetry*`). During graceful shutdown, pending metrics are exported, with a 5 s limit.

The resource always includes `service.instance.id`, a different UUID per process. Each container or Lambda environment accumulates its own counters: without that identifier, several processes would write to the same series and the backend would see jumps and resets.

## Export

How a measurement travels to the backend, the differences between OTLP and CloudWatch EMF, per-invocation export in Lambda, temporality, CloudWatch cost and performance impact: [`guides::metrics_export`](crate::guides::metrics_export).

In short: for CloudWatch as the destination and Lambda deployments, `OTEL_METRICS_EXPORTER=emf`; for another backend or containers, `otlp` with a collector. In Lambda, both export at the end of each invocation, after delivering the response.

## Core metrics

They follow the OpenTelemetry semantic conventions:

| Metric | Type | Attributes |
|---|---|---|
| `http.server.request.duration` (s) | Histogram | `http.request.method`, `http.route`, `http.response.status_code`, `url.scheme`, `error.type` on `5xx` |
| `http.server.active_requests` | UpDownCounter | `http.request.method`, `url.scheme` |
| `db.client.connection.count` | Observable UpDownCounter | `db.client.connection.state` (`idle`/`used`), `db.client.connection.pool.name` |
| `db.client.connection.max` | Observable UpDownCounter | `db.client.connection.pool.name` |
| `db.client.connection.pending_requests` | Observable UpDownCounter | `db.client.connection.pool.name` |
| `mcp.server.operation.duration` (s) | Histogram | Only with `.mcp()`: `mcp.method.name` (`tools/call`), `gen_ai.tool.name` (a registered tool), `error.type` on failure (`invalid_arguments`, `validation_error`, `not_found`, `forbidden`, `insufficient_scope`, `conflict`, `invalid_cursor`, `service_unavailable`, `internal_error`) |

- `http.route` is the Axum template (`/users/{id}`), never the concrete path. Unknown routes (`404` without a template) omit the attribute.
- Non-standard methods are grouped as `_OTHER`.
- Metrics include `500` responses from panics and `503` responses from timeouts. A request cancelled by the client stops counting as active, but records no duration.
- `/health` probes and CORS preflight requests are not measured.
- Each MCP tool call counts in `http.server.request.duration` (`POST /mcp`) and in `mcp.server.operation.duration`, which distinguishes the tool and the business result: a tool error responds HTTP `200` with `isError`. Unknown tools are not recorded, because the client chooses their name.
- The histogram buckets are the recommended ones: 5 ms to 10 s.
- In the Lambda runtime only `http.server.request.duration` is recorded. State metrics (in-flight requests and pool) add nothing in Lambda: export happens after responding, when there are no requests in flight, and each environment has its own short-lived pool. They would only add log lines and billed metrics on every invocation.

## Business metrics

Core metrics already cover traffic, latency and errors for **all** routes. A business metric is added only when it shows something those do not. Follow these rules without reinterpreting them.

### When to add one

Apply the first row that fits:

| Situation | Decision | Example |
|---|---|---|
| The fact is equivalent to a route and an HTTP status | **Do not add**: it is already `http.server.request.duration` with `http.route` and `http.response.status_code` | Product created = `POST /products` with `201` |
| The fact happens without its own route, inside another operation | **Always add** a counter | Automatic sign-up on first access (`users.provisioned`), retry, use of a fallback provider |
| A business rule rejects for different reasons that share an HTTP status | Add **only if the task asks for it**: counter with the reason as an attribute | `orders.rejected` with `orders.rejection_reason` |
| Business magnitude of a confirmed operation | Add **only if the task asks for it**: histogram | Items per order (`orders.items`) |
| Current state: totals, stock, pending items | **Do not add**: query it in SQL or BI. Never observable instruments that query the database | Number of users |
| Duration of an internal step: a query, an external call | **Do not add**: that belongs to traces | Time of a query |
| Monetary amounts | **Stop and agree** on currency, unit and precision | Billing |

### Fixed conventions

| Element | Rule |
|---|---|
| Struct | `<Module>Metrics` in `src/modules/<module>/application/metrics.rs`. Only if the fact is known by an adapter without a use case (e.g. a `UserResolver`), in `infrastructure/metrics.rs`. Re-exported from the `mod.rs` of its layer |
| Constructor | `new(meter: &Meter)` creates all instruments. Derives `Clone` |
| Meter | `wx_api::metrics::meter("<module>")`, created in `build_app` and passed to the constructor of whoever records (`router` → `UseCases::new`, or the adapter) |
| Methods | One per fact, named after the fact (`rejected`, `confirmed`). They take enums or numbers, never `&str`, `String` or `KeyValue`: attributes are built inside |
| Counter name | `<module>.<fact as past participle>`: `users.provisioned`, `orders.rejected` |
| Histogram name | `<module>.<magnitude>`: `orders.items` |
| Unit | Counts: `{<singular entity>}` (`{user}`, `{order}`, `{item}`). Magnitudes: UCUM (`s`, `By`) |
| Type | `u64_counter` for facts; `u64_histogram` for integer quantities and `f64_histogram` for continuous ones, always with explicit `with_boundaries` |
| Attributes | At most two. Key `<module>.<attribute>`; value from a closed enum with `as_str()`. Never IDs, emails, received text or error messages |
| Description | One English sentence with `with_description`, like the core ones |
| Timing | After the repository confirms the result. Never before writing nor inside the body of `database::transaction`, which may be retried. If only the SQL knows what happened, return it in the result (e.g. `RETURNING (xmax = 0) AS inserted` in an `INSERT … ON CONFLICT`) |

Use `wx_api::opentelemetry` instead of adding another dependency: two versions of the API do not share a provider and metrics would be lost without an error. A `Meter` obtained outside `build_app` (before `run` installs the provider) exports nothing.

### Complete example

Suppose the task asks to measure orders rejected by reason and the size of confirmed ones.

```rust,ignore
// src/modules/orders/application/metrics.rs
use wx_api::opentelemetry::{
    KeyValue,
    metrics::{Counter, Histogram, Meter},
};

/// Rejection reasons: a closed list, never received text.
#[derive(Debug, Clone, Copy)]
pub enum RejectionReason {
    OutOfStock,
    CreditLimit,
}

impl RejectionReason {
    fn as_str(self) -> &'static str {
        match self {
            Self::OutOfStock => "out_of_stock",
            Self::CreditLimit => "credit_limit",
        }
    }
}

#[derive(Clone)]
pub struct OrderMetrics {
    rejected: Counter<u64>,
    items: Histogram<u64>,
}

impl OrderMetrics {
    pub fn new(meter: &Meter) -> Self {
        Self {
            rejected: meter
                .u64_counter("orders.rejected")
                .with_unit("{order}")
                .with_description("Orders rejected by a business rule")
                .build(),
            items: meter
                .u64_histogram("orders.items")
                .with_unit("{item}")
                .with_description("Items per confirmed order")
                .with_boundaries(vec![1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0])
                .build(),
        }
    }

    pub fn rejected(&self, reason: RejectionReason) {
        let attributes = [KeyValue::new("orders.rejection_reason", reason.as_str())];
        self.rejected.add(1, &attributes);
    }

    pub fn confirmed(&self, items: u64) {
        self.items.record(items, &[]);
    }
}
```

The use case records according to the repository's result enum, after the statement has finished:

```rust,ignore
// src/modules/orders/application/use_cases.rs
pub async fn place_order(&self, customer: Uuid, order: NewOrder) -> Result<Order, ApplicationError> {
    let items = order.lines.len() as u64;
    match self.repository.place(customer, &order).await? {
        OrderPlacement::Placed(order) => {
            self.metrics.confirmed(items);
            Ok(order)
        }
        OrderPlacement::OutOfStock => {
            self.metrics.rejected(RejectionReason::OutOfStock);
            Err(ApplicationError::Conflict {
                code: "out_of_stock",
                message: "Not enough stock",
            })
        }
        OrderPlacement::CreditLimit => {
            self.metrics.rejected(RejectionReason::CreditLimit);
            Err(ApplicationError::Conflict {
                code: "credit_limit_exceeded",
                message: "The order exceeds the available credit",
            })
        }
    }
}
```

Composition in `build_app`:

```rust,ignore
let order_metrics = OrderMetrics::new(&wx_api::metrics::meter("orders"));
let (order_router, order_api) =
    orders::router::router(order_repository, signer.clone(), order_metrics);
```

Business metrics do not reach the domain: the repository returns the result and the use case records.

## Testing

Enable the `test-util` feature only in the development dependencies:

```toml
[dev-dependencies]
wx-api = { git = "https://github.com/wixet-com/wixet-api", rev = "…", default-features = false, features = ["test-util"] }
```

[`metrics::testing::TestMetrics`](crate::metrics::testing::TestMetrics) creates a local in-memory provider without touching the global one, so tests run in parallel. Each new metric is tested in the case that records it **and** in one that must not record it:

```rust,ignore
use wx_api::metrics::testing::{TestMetrics, attribute};

let metrics = TestMetrics::new();
let cases = UseCases::new(repository, signer, OrderMetrics::new(&metrics.meter()));

cases.place_order(customer, order_without_stock).await.unwrap_err();
let points = metrics.points("orders.rejected");
assert_eq!(points.len(), 1);
assert_eq!(attribute(&points[0].0, "orders.rejection_reason").as_deref(), Some("out_of_stock"));
assert_eq!(metrics.total("orders.items"), 0.0);
```

`points` returns one point per attribute combination (sum for counters, number of observations for histograms) and `total` sums them all.
