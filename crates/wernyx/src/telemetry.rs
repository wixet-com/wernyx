//! OpenTelemetry SDK of the `otel` feature: metrics ([`crate::metrics`]) and traces.
//!
//! Traces are exported with OTLP/HTTP when `OTEL_TRACES_EXPORTER=otlp`. The spans are the
//! ones the `tracing` crate already produces: the request span of the core (linked to the
//! caller through the W3C `traceparent` header), the MCP tool spans and every span of the
//! application (`#[tracing::instrument]`). See [`guides::traces`](crate::guides::traces).

use opentelemetry::trace::TracerProvider as _;
use opentelemetry_otlp::SpanExporter;
use opentelemetry_sdk::{Resource, propagation::TraceContextPropagator, trace::SdkTracerProvider};
use tracing_subscriber::{Layer as _, filter::filter_fn};

use crate::{
    components::TracingLayer,
    error::{ConfigError, ensure_config},
    metrics::provider::{self, MetricsProvider, SHUTDOWN_TIMEOUT},
};

/// Instrumentation scope of the spans exported by the core.
const TRACER_NAME: &str = "wernyx";

/// Trace exporter chosen with `OTEL_TRACES_EXPORTER`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TracesExporter {
    /// No traces (default): enabling them is an explicit decision, because it needs a
    /// destination that accepts them.
    None,
    Otlp,
}

impl TracesExporter {
    /// Single selection: an unknown value or a list stops startup, with no fallback.
    fn parse(value: &str) -> Result<Self, ConfigError> {
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "none" => Ok(Self::None),
            "otlp" => Ok(Self::Otlp),
            _ => Err(ConfigError::of(
                "OTEL_TRACES_EXPORTER",
                "OTEL_TRACES_EXPORTER must be otlp or none",
            )),
        }
    }
}

/// OpenTelemetry configuration read at startup, before the `tracing` subscriber is installed
/// so that the trace layer can join it.
pub(crate) struct Telemetry {
    service: String,
    resource: Resource,
    traces: Option<SdkTracerProvider>,
    metrics: Option<MetricsProvider>,
}

impl Telemetry {
    /// `None` with `OTEL_SDK_DISABLED=true`. Otherwise requires `OTEL_SERVICE_NAME` (without
    /// it everything would be published as `unknown_service`) and, with
    /// `OTEL_TRACES_EXPORTER=otlp`, builds the tracer provider. Does not access the network.
    pub fn from_env(lambda: bool) -> Result<Option<Self>, ConfigError> {
        if sdk_disabled(std::env::var("OTEL_SDK_DISABLED").ok().as_deref())? {
            return Ok(None);
        }
        let service = std::env::var("OTEL_SERVICE_NAME").unwrap_or_default();
        ensure_config!(
            !service.trim().is_empty(),
            "OTEL_SERVICE_NAME",
            "Missing OTEL_SERVICE_NAME, required with the otel feature"
        );
        // One resource for metrics and traces: the same `service.instance.id` in both.
        let resource = provider::resource(lambda);
        let traces = match TracesExporter::parse(
            &std::env::var("OTEL_TRACES_EXPORTER").unwrap_or_default(),
        )? {
            TracesExporter::None => None,
            TracesExporter::Otlp => {
                // Headers may carry backend keys: neither the destination nor the exporter's
                // detailed error is logged. Endpoint, headers and timeout come from the
                // standard `OTEL_EXPORTER_OTLP_*` variables and the sampler from
                // `OTEL_TRACES_SAMPLER`.
                let exporter = SpanExporter::builder().with_http().build().map_err(|_| {
                    ConfigError::new("Invalid OTLP configuration in OTEL_EXPORTER_OTLP_*")
                })?;
                Some(
                    SdkTracerProvider::builder()
                        .with_resource(resource.clone())
                        .with_batch_exporter(exporter)
                        .build(),
                )
            }
        };
        Ok(Some(Self {
            service: service.trim().to_owned(),
            resource,
            traces,
            metrics: None,
        }))
    }

    /// Layer that turns `tracing` spans into OpenTelemetry spans, if traces are enabled.
    pub fn tracing_layer(&self) -> Option<TracingLayer> {
        let tracer = self.traces.as_ref()?.tracer(TRACER_NAME);
        Some(Box::new(
            tracing_opentelemetry::layer()
                .with_tracer(tracer)
                // The Lambda runtime wraps each invocation in its own span; the request span
                // is the root (or continues the caller's trace) instead.
                .with_filter(filter_fn(|metadata| {
                    !metadata.target().starts_with("lambda_runtime")
                })),
        ))
    }

    /// Installs the global providers once the subscriber exists (so that their startup is
    /// logged) and before `build_app` (so that the application's `Meter`s use them).
    pub fn start(&mut self) -> Result<(), ConfigError> {
        if let Some(traces) = &self.traces {
            opentelemetry::global::set_tracer_provider(traces.clone());
            // Lets the application propagate the context in its own outgoing calls.
            opentelemetry::global::set_text_map_propagator(TraceContextPropagator::new());
            tracing::info!(
                service = self.service,
                exporter = "otlp",
                "OpenTelemetry traces enabled"
            );
        }
        self.metrics = Some(provider::init(self.resource.clone(), &self.service)?);
        Ok(())
    }

    /// Task that exports metrics and spans at the end of each Lambda invocation: the process
    /// may be frozen, or destroyed, right after it.
    #[cfg(feature = "runtime-lambda")]
    pub fn flusher(&self) -> crate::lambda::Flush {
        let metrics = self.metrics.as_ref().map(MetricsProvider::flusher);
        let traces = self.traces.clone();
        std::sync::Arc::new(move || {
            let metrics = metrics.clone();
            let traces = traces.clone();
            Box::pin(async move {
                let metrics = async {
                    if let Some(flush) = metrics {
                        flush().await;
                    }
                };
                let traces = async {
                    if let Some(traces) = traces {
                        flush_traces(traces, provider::FLUSH_TIMEOUT).await;
                    }
                };
                tokio::join!(metrics, traces);
            })
        })
    }

    /// Exports what is pending before the process ends, with a time limit.
    pub async fn shutdown(self) {
        if let Some(traces) = self.traces {
            let task = tokio::task::spawn_blocking(move || traces.shutdown());
            match tokio::time::timeout(SHUTDOWN_TIMEOUT, task).await {
                Ok(Ok(Ok(()))) => {}
                Ok(Ok(Err(_))) => tracing::warn!("Failed to export the final traces"),
                Ok(Err(_)) | Err(_) => {
                    tracing::warn!("Traces exporter shutdown did not finish in time");
                }
            }
        }
        if let Some(metrics) = self.metrics {
            metrics.shutdown().await;
        }
    }
}

/// `OTEL_SDK_DISABLED`: `true` disables metrics and traces.
fn sdk_disabled(value: Option<&str>) -> Result<bool, ConfigError> {
    match value
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "true" => Ok(true),
        "" | "false" => Ok(false),
        _ => Err(ConfigError::of(
            "OTEL_SDK_DISABLED",
            "OTEL_SDK_DISABLED must be true or false",
        )),
    }
}

/// Exports the finished spans without waiting for the batch delay. The exporter blocks: it
/// runs off the async threads and is awaited for at most `timeout`.
#[cfg(feature = "runtime-lambda")]
async fn flush_traces(provider: SdkTracerProvider, timeout: std::time::Duration) {
    let task = tokio::task::spawn_blocking(move || provider.force_flush());
    match tokio::time::timeout(timeout, task).await {
        Ok(Ok(Ok(()))) => {}
        // Without the detail: it may include the exporter's destination.
        Ok(Ok(Err(_))) => tracing::warn!("Failed to export the invocation traces"),
        Ok(Err(_)) | Err(_) => {
            tracing::warn!("Invocation traces export did not finish in time");
        }
    }
}

/// Continues the caller's trace in the request span, if the OpenTelemetry layer is installed.
///
/// Reads only the W3C `traceparent`/`tracestate` headers and never records them. Names the
/// span after the route template (`GET /items/{id}`), marks it as a server span and records
/// `trace_id`, which also appears in the request's logs to go from a log to its trace.
pub(crate) fn link_request(span: &tracing::Span, request: &axum::extract::Request, route: &str) {
    use opentelemetry::{propagation::TextMapPropagator as _, trace::TraceContextExt as _};
    use tracing_opentelemetry::OpenTelemetrySpanExt as _;

    let parent = TraceContextPropagator::new().extract(&Headers(request.headers()));
    // Without the layer (traces disabled) or with the span filtered out, there is nothing to do.
    if span.set_parent(parent).is_err() {
        return;
    }
    let method = request.method().as_str();
    // The name and kind must be set before the span starts, which `context()` below does.
    span.record(
        "otel.name",
        match route {
            "-" => method.to_owned(),
            route => format!("{method} {route}"),
        },
    );
    span.record("otel.kind", "server");
    span.record("http.request.method", method);
    if route != "-" {
        span.record("http.route", route);
    }
    let trace_id = span.context().span().span_context().trace_id();
    span.record("trace_id", tracing::field::display(trace_id));
}

/// Records the response status in the request span, if it is exported: `5xx` marks the span as
/// failed, as the HTTP semantic conventions require for servers.
pub(crate) fn record_response(span: &tracing::Span, status: axum::http::StatusCode) {
    use opentelemetry::trace::TraceContextExt as _;
    use tracing_opentelemetry::OpenTelemetrySpanExt as _;

    if !span.context().span().span_context().is_valid() {
        return;
    }
    span.record("http.response.status_code", status.as_u16());
    if status.is_server_error() {
        span.record("otel.status_code", "error");
    }
}

struct Headers<'a>(&'a axum::http::HeaderMap);

impl opentelemetry::propagation::Extractor for Headers<'_> {
    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(|value| value.to_str().ok())
    }

    fn keys(&self) -> Vec<&str> {
        self.0.keys().map(axum::http::HeaderName::as_str).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traces_are_opt_in_with_a_closed_selection() {
        assert_eq!(TracesExporter::parse("").unwrap(), TracesExporter::None);
        assert_eq!(TracesExporter::parse("none").unwrap(), TracesExporter::None);
        assert_eq!(
            TracesExporter::parse(" OTLP ").unwrap(),
            TracesExporter::Otlp
        );
        for invalid in ["console", "zipkin", "otlp,console", "jaeger"] {
            let error = TracesExporter::parse(invalid).unwrap_err();
            assert_eq!(error.setting(), Some("OTEL_TRACES_EXPORTER"));
        }
    }

    mod spans {
        use axum::{
            Router,
            body::Body,
            http::{Request, StatusCode},
            routing::get,
        };
        use opentelemetry::trace::{SpanKind, Status, TraceId};
        use opentelemetry_sdk::trace::{InMemorySpanExporter, SpanData};
        use tower::ServiceExt as _;
        use tracing::Instrument as _;
        use tracing_subscriber::layer::SubscriberExt as _;

        use super::*;
        use crate::configuration::HttpConfiguration;

        const PARENT: &str = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";

        /// Sends `request` through the core layers with the same OpenTelemetry layer as
        /// `Telemetry::tracing_layer` and returns the exported spans.
        async fn exported(request: Request<Body>, traces: bool) -> (StatusCode, Vec<SpanData>) {
            let exporter = InMemorySpanExporter::default();
            let provider = SdkTracerProvider::builder()
                .with_simple_exporter(exporter.clone())
                .build();
            let telemetry = Telemetry {
                service: "test".into(),
                resource: Resource::builder().build(),
                traces: traces.then(|| provider.clone()),
                metrics: None,
            };
            let subscriber = tracing_subscriber::registry().with(telemetry.tracing_layer());
            let _guard = tracing::subscriber::set_default(subscriber);

            let router = Router::new()
                .route(
                    "/items/{id}",
                    get(|| async {
                        async {}.instrument(tracing::info_span!("load_item")).await;
                        "ok"
                    }),
                )
                .route("/fail", get(|| async { StatusCode::INTERNAL_SERVER_ERROR }));
            let meter = opentelemetry::global::meter("test");
            let router =
                crate::observability::apply_layers(router, &HttpConfiguration::default(), &meter);
            let status = router.oneshot(request).await.unwrap().status();
            provider.force_flush().unwrap();
            (status, exporter.get_finished_spans().unwrap())
        }

        fn request(uri: &str, traceparent: Option<&str>) -> Request<Body> {
            let mut builder = Request::get(uri);
            if let Some(traceparent) = traceparent {
                builder = builder.header("traceparent", traceparent);
            }
            builder.body(Body::empty()).unwrap()
        }

        fn attribute(span: &SpanData, key: &str) -> Option<String> {
            span.attributes
                .iter()
                .find(|attribute| attribute.key.as_str() == key)
                .map(|attribute| attribute.value.to_string())
        }

        #[tokio::test]
        async fn the_request_span_continues_the_callers_trace() {
            let (status, spans) = exported(request("/items/42", Some(PARENT)), true).await;
            assert_eq!(status, StatusCode::OK);
            let server = spans
                .iter()
                .find(|span| span.name == "GET /items/{id}")
                .unwrap();
            assert_eq!(server.span_kind, SpanKind::Server);
            assert_eq!(
                server.span_context.trace_id(),
                TraceId::from_hex("4bf92f3577b34da6a3ce929d0e0e4736").unwrap()
            );
            assert_eq!(server.parent_span_id.to_string(), "00f067aa0ba902b7");
            assert_eq!(
                attribute(server, "http.route").as_deref(),
                Some("/items/{id}")
            );
            assert_eq!(
                attribute(server, "http.request.method").as_deref(),
                Some("GET")
            );
            assert_eq!(
                attribute(server, "http.response.status_code").as_deref(),
                Some("200")
            );
            assert_eq!(
                attribute(server, "trace_id").as_deref(),
                Some("4bf92f3577b34da6a3ce929d0e0e4736")
            );
            assert_eq!(server.status, Status::Unset);
            // Headers are never recorded, not even the one that carried the context.
            assert!(attribute(server, "traceparent").is_none());

            // Spans of the application are children of the request span.
            let child = spans.iter().find(|span| span.name == "load_item").unwrap();
            assert_eq!(child.parent_span_id, server.span_context.span_id());
            assert_eq!(
                child.span_context.trace_id(),
                server.span_context.trace_id()
            );
        }

        #[tokio::test]
        async fn without_a_caller_the_request_starts_a_trace() {
            let (_, spans) = exported(request("/items/42", None), true).await;
            let server = spans
                .iter()
                .find(|span| span.name == "GET /items/{id}")
                .unwrap();
            assert_ne!(server.span_context.trace_id(), TraceId::INVALID);
            assert_eq!(
                attribute(server, "trace_id"),
                Some(server.span_context.trace_id().to_string())
            );
        }

        #[tokio::test]
        async fn server_errors_mark_the_span_as_failed() {
            let (status, spans) = exported(request("/fail", Some(PARENT)), true).await;
            assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
            let server = spans.iter().find(|span| span.name == "GET /fail").unwrap();
            assert!(matches!(server.status, Status::Error { .. }));
            assert_eq!(
                attribute(server, "http.response.status_code").as_deref(),
                Some("500")
            );
        }

        #[tokio::test]
        async fn unmatched_routes_are_named_after_the_method_only() {
            let (_, spans) = exported(request("/missing/123", None), true).await;
            assert!(spans.iter().any(|span| span.name == "GET"));
            assert!(!spans.iter().any(|span| span.name.contains("123")));
        }

        #[tokio::test]
        async fn nothing_is_exported_without_the_layer() {
            let (status, spans) = exported(request("/items/42", Some(PARENT)), false).await;
            assert_eq!(status, StatusCode::OK);
            assert!(spans.is_empty());
        }
    }

    #[test]
    fn sdk_disabled_accepts_only_booleans() {
        assert!(!sdk_disabled(None).unwrap());
        assert!(!sdk_disabled(Some("false")).unwrap());
        assert!(sdk_disabled(Some(" TRUE ")).unwrap());
        assert!(sdk_disabled(Some("yes")).is_err());
    }
}
