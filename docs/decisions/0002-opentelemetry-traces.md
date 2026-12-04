# 0002 — Optional OpenTelemetry traces from the `tracing` spans

- **Status:** accepted
- **Date:** 2026-12-03
- **Affected guides:** [traces](../traces.md), [metrics](../metrics.md), [configuration](../configuration.md)

## Context

The `otel` feature exported metrics, but not traces. The logs already had one span per request (`http_request`) with `request_id` and `user_id`, and applications use `tracing` for their logs. What was missing was seeing where a request's time goes and linking it to the service that calls it.

## Decision

1. **Export the existing `tracing` spans** with `tracing-opentelemetry`, instead of instrumenting twice. The request span gets a name (`GET /items/{id}`), kind `server`, HTTP attributes and error status on `5xx`. MCP tools have their own span. Any application span (`#[tracing::instrument]`) is exported without additional configuration.
2. **Optional, chosen at startup.** `OTEL_TRACES_EXPORTER=otlp` enables them; unset or `none`, disabled. No new feature: `otel` already brings the SDK, and features must be additive with selection by configuration. The OpenTelemetry specification uses `otlp` by default; not here, so that upgrading the library does not start exporting (and logging connection errors) in deployments that only wanted metrics.
3. **OTLP/HTTP only.** No gRPC or proprietary exporters: X-Ray and other backends are reached through a collector (ADOT in Lambda).
4. **W3C propagation.** `traceparent`/`tracestate` are read, never logged, and the global propagator is installed so that the application propagates in its outgoing calls.
5. **Standard sampling.** `parentbased_always_on` by default, configurable with `OTEL_TRACES_SAMPLER`. It is documented that with that value the client decides whether its request is exported.
6. **Lambda.** Export at the end of each invocation, together with the metrics. The `lambda_runtime` invocation span is not exported: the root is the request.
7. **Same resource as the metrics**, with the same `service.instance.id`, to relate both signals of a process.
8. **No automatic SQL instrumentation.** tokio-postgres/Cornucopia do not offer it and wrapping the client would change the public API. Applications instrument their repositories (see the traces guide).

## Rejected alternatives

| Alternative | Why not |
|---|---|
| Instrument with the OpenTelemetry API directly | It would duplicate the request span and force applications to use two APIs |
| Have each application add the layer with `Components::tracing_layer` | Each one would have to repeat the provider, the resource, the propagator and the per-invocation flush in Lambda, which is the hard part to get right |
| Separate `otel-traces` feature | Choosing the exporter is a deployment decision, not a compile-time one; the rule of additive features and selection at startup calls for this |
| Traces enabled by default with `otel` | It would change the behaviour of existing deployments on upgrade |
| Ignore the client's sampling flag by default | It would break distributed traces between our own services, the normal case; public APIs have `traceidratio` |

## Consequences

- Without traces enabled, nothing changes: the new span fields (`trace_id`, `otel.*`, `http.*`) stay empty and do not appear in the logs.
- The data rules for logs apply to spans: no headers, tokens, bodies or personal data. Unlike metrics, span attributes may have high cardinality.
- `RUST_LOG` also filters what is exported.
- In JSON, a log emitted inside an application span shows that span's fields and not the request's (`request_id`, `trace_id`): the log format only includes the current span. Core logs (internal errors, response) are emitted in the request span and are not affected.
- An application that propagates by hand uses `wx_api::tracing_opentelemetry`: with another version of the crate the context arrives empty.
