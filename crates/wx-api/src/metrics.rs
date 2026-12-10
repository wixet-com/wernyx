//! OpenTelemetry metrics for HTTP and the PostgreSQL pool.
//!
//! The core depends only on the OpenTelemetry API: without an installed provider, the
//! instruments do nothing and their cost is negligible. The `otel` feature adds the SDK and
//! the OTLP and CloudWatch EMF exporters, which [`crate::run`] configures with the `OTEL_*` variables.
//!
//! Applications record their business metrics with [`meter`] or with
//! `wx_api::opentelemetry::global::meter`, without adding another version of the API.
//!
//! Attributes have bounded cardinality: route template (never the concrete path),
//! normalized method and status code. Do not include user identifiers, resource
//! IDs, query strings or received values as attributes.

use std::time::Instant;

use axum::{
    extract::{MatchedPath, Request, State},
    http::Method,
    middleware::Next,
    response::Response,
};
use deadpool_postgres::Pool;
use opentelemetry::{
    KeyValue,
    metrics::{Histogram, Meter, UpDownCounter},
};

#[cfg(feature = "otel")]
pub(crate) mod emf;
#[cfg(feature = "otel")]
pub(crate) mod provider;

/// Instrumentation scope name for the core's metrics.
pub const METER_NAME: &str = "wx-api";

/// Duration histogram boundaries recommended by the HTTP semantic conventions.
pub(crate) const DURATION_BOUNDARIES: [f64; 14] = [
    0.005, 0.01, 0.025, 0.05, 0.075, 0.1, 0.25, 0.5, 0.75, 1.0, 2.5, 5.0, 7.5, 10.0,
];

/// `Meter` from the global provider for the application's own metrics.
///
/// It must be obtained inside `build_app` or later: [`crate::run`] installs the provider
/// before calling the factory. A `Meter` obtained earlier has no effect.
pub fn meter(name: &'static str) -> Meter {
    opentelemetry::global::meter(name)
}

/// HTTP instruments following the OpenTelemetry semantic conventions.
#[derive(Clone)]
pub(crate) struct HttpMetrics {
    duration: Histogram<f64>,
    /// `None` without state metrics, as in Lambda (see `Runtime::state_metrics`).
    active: Option<UpDownCounter<i64>>,
}

impl HttpMetrics {
    pub fn new(meter: &Meter, state_metrics: bool) -> Self {
        Self {
            duration: meter
                .f64_histogram("http.server.request.duration")
                .with_unit("s")
                .with_description("Duration of handled HTTP requests")
                .with_boundaries(DURATION_BOUNDARIES.to_vec())
                .build(),
            active: state_metrics.then(|| {
                meter
                    .i64_up_down_counter("http.server.active_requests")
                    .with_unit("{request}")
                    .with_description("HTTP requests in flight")
                    .build()
            }),
        }
    }
}

/// Decrements the in-flight request even if the future is cancelled (client disconnected).
struct ActiveRequest {
    counter: UpDownCounter<i64>,
    attributes: [KeyValue; 2],
}

impl Drop for ActiveRequest {
    fn drop(&mut self) {
        self.counter.add(-1, &self.attributes);
    }
}

fn method_name(method: &Method) -> &'static str {
    match *method {
        Method::GET => "GET",
        Method::POST => "POST",
        Method::PUT => "PUT",
        Method::PATCH => "PATCH",
        Method::DELETE => "DELETE",
        Method::HEAD => "HEAD",
        Method::OPTIONS => "OPTIONS",
        Method::TRACE => "TRACE",
        Method::CONNECT => "CONNECT",
        // Arbitrary methods must not create new series.
        _ => "_OTHER",
    }
}

pub(crate) async fn record_http(
    State(metrics): State<HttpMetrics>,
    request: Request,
    next: Next,
) -> Response {
    let method = method_name(request.method());
    // Without a template (404 for unknown routes) the attribute is omitted: the concrete path
    // would have unbounded cardinality.
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map(|path| path.as_str().to_owned());
    let base = [
        KeyValue::new("http.request.method", method),
        KeyValue::new("url.scheme", "http"),
    ];
    let _active = metrics.active.as_ref().map(|counter| {
        counter.add(1, &base);
        ActiveRequest {
            counter: counter.clone(),
            attributes: base.clone(),
        }
    });
    let started = Instant::now();
    let response = next.run(request).await;
    let status = response.status();
    let mut attributes = Vec::with_capacity(5);
    attributes.extend(base);
    attributes.push(KeyValue::new(
        "http.response.status_code",
        i64::from(status.as_u16()),
    ));
    if let Some(route) = route {
        attributes.push(KeyValue::new("http.route", route));
    }
    if status.is_server_error() {
        attributes.push(KeyValue::new("error.type", status.as_str().to_owned()));
    }
    metrics
        .duration
        .record(started.elapsed().as_secs_f64(), &attributes);
    response
}

/// Registers the pool state as observable instruments, read on every export.
/// [`crate::run`] does not call it in Lambda (see `Runtime::state_metrics`).
pub(crate) fn register_pool_metrics(meter: &Meter, pool: &Pool) {
    const POOL_NAME: &str = "postgres";
    let name = || KeyValue::new("db.client.connection.pool.name", POOL_NAME);

    let observed = pool.clone();
    meter
        .i64_observable_up_down_counter("db.client.connection.count")
        .with_unit("{connection}")
        .with_description("Pool connections by state")
        .with_callback(move |observer| {
            let status = observed.status();
            let idle = i64::try_from(status.available).unwrap_or(i64::MAX);
            let total = i64::try_from(status.size).unwrap_or(i64::MAX);
            observer.observe(
                idle,
                &[name(), KeyValue::new("db.client.connection.state", "idle")],
            );
            observer.observe(
                total.saturating_sub(idle),
                &[name(), KeyValue::new("db.client.connection.state", "used")],
            );
        })
        .build();

    let observed = pool.clone();
    meter
        .i64_observable_up_down_counter("db.client.connection.max")
        .with_unit("{connection}")
        .with_description("Maximum pool size")
        .with_callback(move |observer| {
            let max = i64::try_from(observed.status().max_size).unwrap_or(i64::MAX);
            observer.observe(max, &[name()]);
        })
        .build();

    let observed = pool.clone();
    meter
        .i64_observable_up_down_counter("db.client.connection.pending_requests")
        .with_unit("{request}")
        .with_description("Requests waiting for a free connection")
        .with_callback(move |observer| {
            let waiting = i64::try_from(observed.status().waiting).unwrap_or(i64::MAX);
            observer.observe(waiting, &[name()]);
        })
        .build();
}

/// In-memory metrics provider for application tests.
///
/// Available with the `test-util` feature, enabled only in `[dev-dependencies]`:
///
/// ```toml
/// [dev-dependencies]
/// wx-api = { git = "https://github.com/wixet-com/wixet-api", rev = "…", default-features = false, features = ["test-util"] }
/// ```
///
/// Each [`TestMetrics`](testing::TestMetrics) is independent and does not touch the global
/// provider, so tests can run in parallel.
#[cfg(any(test, feature = "test-util"))]
pub mod testing {
    use opentelemetry::{KeyValue, metrics::MeterProvider};
    use opentelemetry_sdk::metrics::{
        InMemoryMetricExporter, SdkMeterProvider,
        data::{AggregatedMetrics, MetricData},
    };

    /// Local provider with an in-memory exporter.
    pub struct TestMetrics {
        provider: SdkMeterProvider,
        exporter: InMemoryMetricExporter,
    }

    impl Default for TestMetrics {
        fn default() -> Self {
            Self::new()
        }
    }

    impl TestMetrics {
        pub fn new() -> Self {
            let exporter = InMemoryMetricExporter::default();
            let provider = SdkMeterProvider::builder()
                .with_periodic_exporter(exporter.clone())
                .build();
            Self { provider, exporter }
        }

        /// `Meter` of the local provider, to pass to the metrics constructor.
        pub fn meter(&self) -> opentelemetry::metrics::Meter {
            self.provider.meter(super::METER_NAME)
        }

        /// Accumulated `(attributes, value)` points of a metric, one per combination of
        /// attributes. For counters it is the sum; for histograms, the number of
        /// observations. Empty if the metric was never recorded.
        pub fn points(&self, name: &str) -> Vec<(Vec<KeyValue>, f64)> {
            self.exporter.reset();
            self.provider.force_flush().expect("metrics flush");
            let exported = self.exporter.get_finished_metrics().expect("metrics");
            let mut points = Vec::new();
            for resource in &exported {
                for scope in resource.scope_metrics() {
                    for metric in scope.metrics().filter(|metric| metric.name() == name) {
                        collect(metric.data(), &mut points);
                    }
                }
            }
            points
        }

        /// Sum of [`points`](Self::points) over all attribute combinations.
        pub fn total(&self, name: &str) -> f64 {
            self.points(name).iter().map(|(_, value)| value).sum()
        }
    }

    fn collect(data: &AggregatedMetrics, points: &mut Vec<(Vec<KeyValue>, f64)>) {
        macro_rules! push {
            ($data:expr, sum) => {
                for point in $data.data_points() {
                    points.push((point.attributes().cloned().collect(), point.value() as f64));
                }
            };
            ($data:expr, histogram) => {
                for point in $data.data_points() {
                    points.push((point.attributes().cloned().collect(), point.count() as f64));
                }
            };
        }
        match data {
            AggregatedMetrics::F64(MetricData::Sum(sum)) => push!(sum, sum),
            AggregatedMetrics::U64(MetricData::Sum(sum)) => push!(sum, sum),
            AggregatedMetrics::I64(MetricData::Sum(sum)) => push!(sum, sum),
            AggregatedMetrics::F64(MetricData::Histogram(histogram)) => push!(histogram, histogram),
            AggregatedMetrics::U64(MetricData::Histogram(histogram)) => push!(histogram, histogram),
            AggregatedMetrics::I64(MetricData::Histogram(histogram)) => push!(histogram, histogram),
            _ => {}
        }
    }

    /// Value of an attribute as text, if present.
    pub fn attribute(attributes: &[KeyValue], key: &str) -> Option<String> {
        attributes
            .iter()
            .find(|value| value.key.as_str() == key)
            .map(|value| value.value.to_string())
    }
}

#[cfg(test)]
mod tests {
    use axum::{
        Router,
        body::Body,
        http::{Request, StatusCode},
        routing::get,
    };
    use deadpool_postgres::{Manager, Pool};
    use tokio_postgres::NoTls;
    use tower::ServiceExt;

    use super::testing::{TestMetrics, attribute};
    use crate::{configuration::HttpConfiguration, observability::apply_layers};

    fn app(metrics: &TestMetrics) -> Router {
        apply_layers(routes(), &HttpConfiguration::default(), &metrics.meter())
    }

    fn routes() -> Router {
        Router::new()
            .route("/items/{id}", get(|| async { "ok" }))
            .route(
                "/boom",
                get(|| async {
                    panic!("test failure");
                    #[allow(unreachable_code)]
                    ""
                }),
            )
    }

    async fn status(app: &Router, method: &str, uri: &str) -> StatusCode {
        app.clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    }

    #[tokio::test]
    async fn records_duration_with_route_template_and_bounded_attributes() {
        let metrics = TestMetrics::new();
        let app = app(&metrics);
        assert_eq!(
            status(&app, "GET", "/items/1?secret=x").await,
            StatusCode::OK
        );
        assert_eq!(status(&app, "GET", "/items/2").await, StatusCode::OK);
        assert_eq!(
            status(&app, "GET", "/boom").await,
            StatusCode::INTERNAL_SERVER_ERROR
        );
        assert_eq!(
            status(&app, "GET", "/desconocida/123").await,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            status(&app, "BREW", "/items/3").await,
            StatusCode::METHOD_NOT_ALLOWED
        );

        let points = metrics.points("http.server.request.duration");
        let find = |route: Option<&str>, method: &str| {
            points
                .iter()
                .find(|(attributes, _)| {
                    attribute(attributes, "http.route").as_deref() == route
                        && attribute(attributes, "http.request.method").as_deref() == Some(method)
                })
                .cloned()
        };

        let (attributes, count) = find(Some("/items/{id}"), "GET").expect("/items series");
        assert_eq!(count, 2.0, "both requests share a series");
        assert_eq!(
            attribute(&attributes, "http.response.status_code").as_deref(),
            Some("200")
        );
        assert_eq!(attribute(&attributes, "error.type"), None);

        let (attributes, _) = find(Some("/boom"), "GET").expect("panic series");
        assert_eq!(attribute(&attributes, "error.type").as_deref(), Some("500"));

        let (attributes, _) = find(None, "GET").expect("unknown route without a template");
        assert_eq!(
            attribute(&attributes, "http.response.status_code").as_deref(),
            Some("404")
        );
        assert!(find(Some("/items/{id}"), "_OTHER").is_some());

        let text = format!("{points:?}");
        for leaked in ["secret", "/items/1", "/desconocida/123", "BREW"] {
            assert!(
                !text.contains(leaked),
                "attribute with a concrete value: {leaked}"
            );
        }

        let active = metrics.points("http.server.active_requests");
        assert!(!active.is_empty());
        assert!(active.iter().all(|(_, value)| *value == 0.0));
    }

    #[tokio::test]
    async fn active_requests_are_released_when_the_request_is_cancelled() {
        let metrics = TestMetrics::new();
        let router = Router::new().route(
            "/slow",
            get(|| async {
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                ""
            }),
        );
        let app = apply_layers(router, &HttpConfiguration::default(), &metrics.meter());
        let request = app.oneshot(Request::get("/slow").body(Body::empty()).unwrap());
        let cancelled = tokio::time::timeout(std::time::Duration::from_millis(20), request).await;
        assert!(cancelled.is_err());
        let active = metrics.points("http.server.active_requests");
        assert!(active.iter().all(|(_, value)| *value == 0.0), "{active:?}");
    }

    fn test_pool() -> Pool {
        let config: tokio_postgres::Config = "host=127.0.0.1 user=test".parse().unwrap();
        Pool::builder(Manager::new(config, NoTls))
            .max_size(7)
            .build()
            .unwrap()
    }

    #[tokio::test]
    async fn without_state_metrics_only_the_duration_is_recorded() {
        let metrics = TestMetrics::new();
        let config = HttpConfiguration {
            state_metrics: false,
            ..HttpConfiguration::default()
        };
        let app = apply_layers(routes(), &config, &metrics.meter());
        assert_eq!(status(&app, "GET", "/items/1").await, StatusCode::OK);

        assert!(!metrics.points("http.server.request.duration").is_empty());
        assert!(
            metrics.points("http.server.active_requests").is_empty(),
            "in-flight requests must not be recorded without state metrics"
        );
    }

    #[tokio::test]
    async fn pool_metrics_report_configured_size() {
        let metrics = TestMetrics::new();
        let pool = test_pool();
        super::register_pool_metrics(&metrics.meter(), &pool);
        let max = metrics.points("db.client.connection.max");
        assert_eq!(max.len(), 1);
        assert_eq!(max[0].1, 7.0);
        assert_eq!(
            attribute(&max[0].0, "db.client.connection.pool.name").as_deref(),
            Some("postgres")
        );
        let count = metrics.points("db.client.connection.count");
        assert_eq!(count.len(), 2, "idle and used states");
        assert!(
            metrics
                .points("db.client.connection.pending_requests")
                .len()
                == 1
        );
    }
}
