# OpenTelemetry traces

A trace follows a request through the services it crosses: each span has a name, start, duration, attributes and a parent. Logs say *what* happened in a request; the trace says *where* the time went and which service failed within a chain of calls.

The core has no parallel instrumentation: it exports the `tracing` spans that the core and the application already produce. With traces disabled, nothing changes in logs or performance.

## Activation

Build with `--features otel` (the same feature as metrics; see [`guides::metrics`](crate::guides::metrics)) and set:

| Variable | Use |
|---|---|
| `OTEL_TRACES_EXPORTER` | `otlp` enables traces; `none` or unset, disabled. Any other value or a list stops startup |
| `OTEL_SERVICE_NAME` | Required with `otel`, same as for metrics |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | Base URL of the OTLP/HTTP collector; `http://localhost:4318` by default. `/v1/traces` is appended |
| `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT` | Full URL for traces, if it differs from the base |
| `OTEL_EXPORTER_OTLP_HEADERS` / `OTEL_EXPORTER_OTLP_TRACES_HEADERS` | Backend headers, e.g. API keys. Not logged |
| `OTEL_EXPORTER_OTLP_TIMEOUT` / `OTEL_EXPORTER_OTLP_TRACES_TIMEOUT` | Maximum time per export, in milliseconds |
| `OTEL_TRACES_SAMPLER` / `OTEL_TRACES_SAMPLER_ARG` | Sampling; `parentbased_always_on` by default. See [Sampling](#sampling) |
| `OTEL_BSP_*` | Batch processor settings (`OTEL_BSP_SCHEDULE_DELAY`, `OTEL_BSP_MAX_QUEUE_SIZE`…) |
| `OTEL_RESOURCE_ATTRIBUTES` | Resource attributes, shared with metrics |
| `OTEL_SDK_DISABLED` | `true` disables metrics and traces without rebuilding |

Traces are optional even when `otel` is compiled in: a deployment that only exported metrics stays the same. Starting with traces logs "OpenTelemetry traces enabled". Metrics and traces share the resource, including `service.instance.id`, so a backend can correlate both from the same process.

There is only an OTLP/HTTP exporter. For AWS X-Ray, use a collector (ADOT or `otel/opentelemetry-collector-contrib`) with its `awsxray` exporter; in Lambda, the ADOT layer includes a local one on `localhost:4318`.

Export errors do not stop the API: the SDK logs them through `tracing` (target `opentelemetry*`). If the collector does not respond, spans accumulate up to `OTEL_BSP_MAX_QUEUE_SIZE` (2048 by default) and further ones are dropped.

## What the core exports

| Span | Name | Attributes |
|---|---|---|
| HTTP request | `GET /items/{id}` (method and route template; only the method if there is no route) | `http.request.method`, `http.route`, `http.response.status_code`, `trace_id`, and those of the log span: `method`, `route`, `path`, `request_id`, `user_id` if the user was hydrated |
| MCP tool | `tools/call <tool>` | `gen_ai.tool.name`, `error.type` on failure (the same values as the `mcp.server.operation.duration` metric) |

- The request span is of kind `server`. A `5xx` marks it as an error; a `4xx` does not, as the HTTP semantic conventions for servers require.
- `/health` probes do not generate spans, same as in logs.
- `trace_id` also appears in every log line of the request: it lets you go from a log to its trace. Without traces, the field does not appear.
- In Lambda, the span of each `lambda_runtime` invocation is not exported: the root is the request span, or the caller's span if the request carries `traceparent`.
- Application spans (`#[tracing::instrument]`, `info_span!`) inside a handler are children of the request span. Log events inside an exported span are added to it as events.

`RUST_LOG` also filters exported spans: a `DEBUG` level span is not exported with `RUST_LOG=info`.

## Propagation

The request span continues the caller's trace if the request carries the W3C `traceparent` header (and `tracestate`). Without it, the request starts a new trace. The core reads those headers and never logs them.

API Gateway (also with a custom domain) and an ALB forward `traceparent` unchanged. The X-Ray-specific header (`X-Amzn-Trace-Id`) is not interpreted.

To propagate the trace in the application's outgoing calls, use the global propagator the core installs:

```rust,ignore
use wx_api::opentelemetry::{global, propagation::Injector};
use wx_api::tracing_opentelemetry::OpenTelemetrySpanExt as _;

struct Headers<'a>(&'a mut reqwest::header::HeaderMap);

impl Injector for Headers<'_> {
    fn set(&mut self, key: &str, value: String) {
        if let (Ok(name), Ok(value)) = (key.parse(), value.parse()) {
            self.0.insert::<reqwest::header::HeaderName>(name, value);
        }
    }
}

let context = tracing::Span::current().context();
let mut headers = reqwest::header::HeaderMap::new();
global::get_text_map_propagator(|propagator| {
    propagator.inject_context(&context, &mut Headers(&mut headers))
});
```

Use `wx_api::tracing_opentelemetry` and not a dependency of your own: with another version, `context()` returns an empty context. With traces disabled, the global propagator injects nothing.

## Sampling

The default sampler, `parentbased_always_on`, exports every request and respects the caller's decision: if `traceparent` arrives with the sampled flag off (`-00`), the request is not exported, and if it is on (`-01`), it is. Since any client can send that header, an external client decides what gets exported.

| Situation | Configuration |
|---|---|
| Low traffic or all internal | Default |
| Limit the volume while respecting traces from your own services | `OTEL_TRACES_SAMPLER=parentbased_traceidratio` and `OTEL_TRACES_SAMPLER_ARG=0.1` |
| Public API: the client must not decide | `OTEL_TRACES_SAMPLER=traceidratio` and `OTEL_TRACES_SAMPLER_ARG` with the fraction. It ignores the caller's flag, although the trace stays linked to it |

The trace identifier is also chosen by the caller. Do not use it as proof of origin, same as `x-request-id`.

## Lambda

With the Lambda runtime, the spans of each invocation are exported when it ends, after delivering the response and together with the metrics, with the same time limit. The environment may be frozen or destroyed right afterwards: without that export they would be lost. The collector must respond quickly; the usual choice is the ADOT layer, which listens on `localhost:4318`.

In the HTTP runtime, spans are exported in batches in the background and graceful shutdown exports the pending ones, with a 5 s limit.

## Data

The log rules apply to traces: never headers, tokens, query strings, bodies or personal data in attributes of your own spans. Unlike metrics, a span attribute may have high cardinality (resource IDs, concrete paths): nothing is aggregated by it.

The request span exports `path` (the concrete path, without query string) and `user_id` (the local UUID, not the email or the issuer's `sub`), same as logs. `request_id` may come from the client.

## What to instrument in the application

The core creates the span of each request and each MCP tool, but does not see what happens inside: SQL queries and calls to other services stay in a single bar, the request's. To break it down, instrumenting the repositories is enough; the rest of the code normally needs nothing.

| Code | Instrument | Why |
|---|---|---|
| Repository methods (`infrastructure/`) | **Always** | It is the time the core does not see: PostgreSQL, including waiting for a pool connection |
| Clients of other services (HTTP, queues, email) | **Always** | Same as a repository. Also propagate the context; see [Propagation](#propagation) |
| Handlers | No | They are the request span, which the core already creates |
| Use cases | No, normally | Each handler calls one, so its span would last as long as the request's. One that coordinates several steps does not need it either: each step shows up through its repository |
| MCP tools | No | The core creates the `tools/call <tool>` span |
| Domain, `bootstrap`, `main` | No | Pure, fast logic, or outside any request |

In a repository, each method has:

```rust,ignore
#[tracing::instrument(name = "items.find", skip_all, fields(db.system.name = "postgresql"))]
async fn find(&self, id: Uuid) -> anyhow::Result<Option<Item>> {
    // ...
}
```

- `name`: `<module>.<method>`. Without it, the span would be named after the method (`find`) and could not be told apart from other modules.
- `skip_all`: mandatory. Without it, `#[instrument]` records all arguments, which may contain personal data. Do not add the query text with values either.
- `db.system.name`: standard attribute that marks the span as a database span; backends use it to classify it. It is optional.

With traces disabled, these attributes cost almost nothing and do not change the logs: they can always stay.

Outside repositories, add a span only where there is time nobody else sees:

- **Expensive CPU work** (generating a PDF, processing an image): an `info_span!` around that step.
- **Tasks outside a request** (a periodic job, a queue consumer): they do not have the core's request span, so each run needs its own root span, or its queries end up loose, with no trace to group them.

What not to do:

- One span per loop item: thousands of spans make export and storage more expensive, and the trace becomes unreadable. One span for the whole loop, if any.
- `#[instrument]` on everything "just in case": the trace fills up with spans that last as long as their parent.
- A span to mark that something happened: a log (`tracing::info!`) is enough for that, and it shows up in the trace as an event at its exact moment. Without personal data.

A custom field is declared empty (`fields(outcome = tracing::field::Empty)`) and filled with `tracing::Span::current().record(...)` once known, always with a value from a closed list. A specific step inside a function is wrapped with `.instrument(tracing::info_span!("step"))` on the future; in `async` code do not use `span.enter()`, because the guard would stay active when yielding at an `.await`.

In JSON, a log emitted inside a custom span carries the fields of that span and not those of the request (`request_id`, `trace_id`): the format only includes the current span. That is why custom spans should wrap concrete operations, such as a query, and not the whole handler.

## Testing

To check the export locally, start a collector with the `debug` exporter (or Jaeger, which accepts OTLP on port 4318) and launch the API with `OTEL_TRACES_EXPORTER=otlp`. Each request should produce a `GET /route` span; with `traceparent: 00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01`, its trace is `4bf92f3577b34da6a3ce929d0e0e4736`.

| Symptom | Cause |
|---|---|
| Startup fails with `OTEL_TRACES_EXPORTER` | A value other than `otlp` or `none` |
| No span arrives | `OTEL_TRACES_EXPORTER` unset, `OTEL_SDK_DISABLED=true`, or the collector is not listening on the endpoint (see the `opentelemetry*` logs) |
| A client's requests are missing | The client sends `traceparent` with sampling off and the sampler is `parentbased_*` |
| Application spans are missing | Their level is below `RUST_LOG` |
