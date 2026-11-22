//! Métricas OpenTelemetry de HTTP y del pool de PostgreSQL.
//!
//! El core depende solo de la API de OpenTelemetry: sin un proveedor instalado, los
//! instrumentos no hacen nada y su coste es despreciable. La feature `otel` añade el SDK y
//! los exportadores OTLP y CloudWatch EMF, que [`crate::run`] configura con las variables `OTEL_*`.
//!
//! Las aplicaciones registran sus métricas de negocio con [`meter`] o con
//! `wx_api::opentelemetry::global::meter`, sin añadir otra versión de la API.
//!
//! Los atributos tienen cardinalidad acotada: plantilla de ruta (nunca la ruta concreta),
//! método normalizado y código de estado. No incluir identificadores de usuario, IDs de
//! recurso, query strings ni valores recibidos como atributos.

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

/// Nombre del ámbito de instrumentación de las métricas del core.
pub const METER_NAME: &str = "wx-api";

/// Límites del histograma de duración recomendados por las convenciones semánticas HTTP.
const DURATION_BOUNDARIES: [f64; 14] = [
    0.005, 0.01, 0.025, 0.05, 0.075, 0.1, 0.25, 0.5, 0.75, 1.0, 2.5, 5.0, 7.5, 10.0,
];

/// Métricas de estado del proceso: peticiones en curso y estado del pool.
///
/// En Lambda no se registran. El envío ocurre después de responder, cuando las peticiones en
/// curso valen siempre 0, y el pool de cada entorno de vida corta dice poco. Solo añadirían
/// líneas de log y métricas facturadas en cada invocación. Las métricas de negocio y la
/// duración HTTP se registran igual en ambos runtimes.
const STATE_METRICS: bool = !cfg!(feature = "runtime-lambda");

/// `Meter` del proveedor global para métricas propias de la aplicación.
///
/// Debe obtenerse dentro de `build_app` o después: [`crate::run`] instala el proveedor
/// antes de llamar a la factoría. Un `Meter` obtenido antes queda sin efecto.
pub fn meter(name: &'static str) -> Meter {
    opentelemetry::global::meter(name)
}

/// Instrumentos HTTP siguiendo las convenciones semánticas de OpenTelemetry.
#[derive(Clone)]
pub(crate) struct HttpMetrics {
    duration: Histogram<f64>,
    /// `None` en Lambda (ver [`STATE_METRICS`]).
    active: Option<UpDownCounter<i64>>,
}

impl HttpMetrics {
    pub fn new(meter: &Meter) -> Self {
        Self {
            duration: meter
                .f64_histogram("http.server.request.duration")
                .with_unit("s")
                .with_description("Duración de las peticiones HTTP atendidas")
                .with_boundaries(DURATION_BOUNDARIES.to_vec())
                .build(),
            active: STATE_METRICS.then(|| {
                meter
                    .i64_up_down_counter("http.server.active_requests")
                    .with_unit("{request}")
                    .with_description("Peticiones HTTP en curso")
                    .build()
            }),
        }
    }
}

/// Resta la petición en curso también si el futuro se cancela (cliente desconectado).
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
        // Métodos arbitrarios no deben crear series nuevas.
        _ => "_OTHER",
    }
}

pub(crate) async fn record_http(
    State(metrics): State<HttpMetrics>,
    request: Request,
    next: Next,
) -> Response {
    let method = method_name(request.method());
    // Sin plantilla (404 de rutas desconocidas) se omite el atributo: la ruta concreta
    // tendría cardinalidad ilimitada.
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

/// Registra el estado del pool como instrumentos observables, leídos en cada exportación.
/// En Lambda no registra nada (ver [`STATE_METRICS`]).
pub(crate) fn register_pool_metrics(meter: &Meter, pool: &Pool) {
    if !STATE_METRICS {
        return;
    }
    const POOL_NAME: &str = "postgres";
    let name = || KeyValue::new("db.client.connection.pool.name", POOL_NAME);

    let observed = pool.clone();
    meter
        .i64_observable_up_down_counter("db.client.connection.count")
        .with_unit("{connection}")
        .with_description("Conexiones del pool por estado")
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
        .with_description("Tamaño máximo del pool")
        .with_callback(move |observer| {
            let max = i64::try_from(observed.status().max_size).unwrap_or(i64::MAX);
            observer.observe(max, &[name()]);
        })
        .build();

    let observed = pool.clone();
    meter
        .i64_observable_up_down_counter("db.client.connection.pending_requests")
        .with_unit("{request}")
        .with_description("Peticiones esperando una conexión libre")
        .with_callback(move |observer| {
            let waiting = i64::try_from(observed.status().waiting).unwrap_or(i64::MAX);
            observer.observe(waiting, &[name()]);
        })
        .build();
}

/// Proveedor de métricas en memoria para pruebas de la aplicación.
///
/// Disponible con la feature `test-util`, que se activa solo en `[dev-dependencies]`:
///
/// ```toml
/// [dev-dependencies]
/// wx-api = { path = "crates/wx-api", default-features = false, features = ["test-util"] }
/// ```
///
/// Cada [`TestMetrics`](testing::TestMetrics) es independiente y no toca el proveedor
/// global, de modo que las pruebas pueden ejecutarse en paralelo.
#[cfg(any(test, feature = "test-util"))]
pub mod testing {
    use opentelemetry::{KeyValue, metrics::MeterProvider};
    use opentelemetry_sdk::metrics::{
        InMemoryMetricExporter, SdkMeterProvider,
        data::{AggregatedMetrics, MetricData},
    };

    /// Proveedor local con exportador en memoria.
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

        /// `Meter` del proveedor local, para pasarlo al constructor de las métricas.
        pub fn meter(&self) -> opentelemetry::metrics::Meter {
            self.provider.meter(super::METER_NAME)
        }

        /// Puntos `(atributos, valor)` acumulados de una métrica, uno por combinación de
        /// atributos. Para contadores es la suma; para histogramas, el número de
        /// observaciones. Vacío si la métrica nunca se registró.
        pub fn points(&self, name: &str) -> Vec<(Vec<KeyValue>, f64)> {
            self.exporter.reset();
            self.provider.force_flush().expect("flush de métricas");
            let exported = self.exporter.get_finished_metrics().expect("métricas");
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

        /// Suma de [`points`](Self::points) para todas las combinaciones de atributos.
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

    /// Valor de un atributo como texto, si está presente.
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
        let router = Router::new()
            .route("/items/{id}", get(|| async { "ok" }))
            .route(
                "/boom",
                get(|| async {
                    panic!("fallo de prueba");
                    #[allow(unreachable_code)]
                    ""
                }),
            );
        apply_layers(router, &HttpConfiguration::default(), &metrics.meter())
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

        let (attributes, count) = find(Some("/items/{id}"), "GET").expect("serie de /items");
        assert_eq!(count, 2.0, "las dos peticiones comparten serie");
        assert_eq!(
            attribute(&attributes, "http.response.status_code").as_deref(),
            Some("200")
        );
        assert_eq!(attribute(&attributes, "error.type"), None);

        let (attributes, _) = find(Some("/boom"), "GET").expect("serie del pánico");
        assert_eq!(attribute(&attributes, "error.type").as_deref(), Some("500"));

        let (attributes, _) = find(None, "GET").expect("ruta desconocida sin plantilla");
        assert_eq!(
            attribute(&attributes, "http.response.status_code").as_deref(),
            Some("404")
        );
        assert!(find(Some("/items/{id}"), "_OTHER").is_some());

        let text = format!("{points:?}");
        for leaked in ["secret", "/items/1", "/desconocida/123", "BREW"] {
            assert!(
                !text.contains(leaked),
                "atributo con valor concreto: {leaked}"
            );
        }

        #[cfg(not(feature = "runtime-lambda"))]
        {
            let active = metrics.points("http.server.active_requests");
            assert!(!active.is_empty());
            assert!(active.iter().all(|(_, value)| *value == 0.0));
        }
    }

    #[cfg(not(feature = "runtime-lambda"))]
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

    #[cfg(feature = "runtime-lambda")]
    #[tokio::test]
    async fn lambda_omits_state_metrics() {
        let metrics = TestMetrics::new();
        super::register_pool_metrics(&metrics.meter(), &test_pool());
        let app = app(&metrics);
        assert_eq!(status(&app, "GET", "/items/1").await, StatusCode::OK);

        assert!(!metrics.points("http.server.request.duration").is_empty());
        for name in [
            "http.server.active_requests",
            "db.client.connection.count",
            "db.client.connection.max",
            "db.client.connection.pending_requests",
        ] {
            assert!(
                metrics.points(name).is_empty(),
                "{name} no debe registrarse en Lambda"
            );
        }
    }

    #[cfg(not(feature = "runtime-lambda"))]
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
        assert_eq!(count.len(), 2, "estados idle y used");
        assert!(
            metrics
                .points("db.client.connection.pending_requests")
                .len()
                == 1
        );
    }
}
