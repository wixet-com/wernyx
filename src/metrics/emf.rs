//! Exportador CloudWatch Embedded Metric Format (EMF), elegido con `OTEL_METRICS_EXPORTER=emf`.
//!
//! Escribe cada exportación como líneas JSON en stdout. En Lambda, CloudWatch Logs recibe stdout
//! y extrae las métricas sin collector, red ni espera. Fuera de Lambda hace falta el agente de
//! CloudWatch para que se extraigan; AWS recomienda OTLP en contenedores.
//!
//! Formato: <https://docs.aws.amazon.com/AmazonCloudWatch/latest/monitoring/CloudWatch_Embedded_Metric_Format_Specification.html>.
//! Las decisiones que el formato deja abiertas siguen al exportador `awsemf` del collector de
//! AWS, para que cambiar de un camino a otro no cambie el significado de las series:
//!
//! - Temporalidad delta: cada documento lleva lo ocurrido desde la exportación anterior.
//! - Contadores y gauges: un número. Histogramas: conjunto estadístico `Count`/`Sum`/`Min`/`Max`
//!   (sin percentiles).
//! - Dimensiones: solo los atributos de cada métrica. En CloudWatch cada combinación de
//!   dimensiones es una métrica facturada: los atributos de recurso (`service.instance.id`,
//!   `faas.*`) cambian con cada entorno y van como campos del log, consultables con Logs
//!   Insights, nunca como dimensiones.

use std::{
    collections::{BTreeMap, HashSet},
    io::Write,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use opentelemetry::KeyValue;
use opentelemetry_sdk::{
    Resource,
    error::{OTelSdkError, OTelSdkResult},
    metrics::{
        Temporality,
        data::{AggregatedMetrics, MetricData, ResourceMetrics},
        exporter::PushMetricExporter,
    },
};
use serde_json::{Map, Value, json};

/// Límite de definiciones de métrica por documento que impone CloudWatch.
const MAX_METRICS_PER_DOCUMENT: usize = 100;
/// Límite de dimensiones por conjunto que impone CloudWatch.
const MAX_DIMENSIONS: usize = 30;

/// Destino de las líneas: stdout en producción, memoria en las pruebas.
type Sink = Box<dyn Fn(&[u8]) -> std::io::Result<()> + Send + Sync>;

pub(crate) struct EmfExporter {
    namespace: String,
    sink: Sink,
}

impl EmfExporter {
    /// Exportador que escribe en stdout con el namespace de CloudWatch indicado.
    pub fn stdout(namespace: String) -> Self {
        Self::new(
            namespace,
            Box::new(|bytes| {
                // Un único bloqueo por exportación: las líneas no se mezclan con los logs.
                let mut stdout = std::io::stdout().lock();
                stdout.write_all(bytes)?;
                stdout.flush()
            }),
        )
    }

    fn new(namespace: String, sink: Sink) -> Self {
        Self { namespace, sink }
    }

    /// Documentos EMF, uno por línea, de una exportación.
    fn render(&self, metrics: &ResourceMetrics, timestamp_ms: u64) -> String {
        let properties = resource_properties(metrics.resource());
        let mut groups: BTreeMap<Vec<(String, String)>, Vec<Entry>> = BTreeMap::new();
        let mut rejected = HashSet::new();
        for scope in metrics.scope_metrics() {
            for metric in scope.metrics() {
                let unit = cloudwatch_unit(metric.unit());
                let mut push =
                    |attributes: Vec<&KeyValue>, value: Value| match dimensions(attributes) {
                        Some(dimensions) => groups.entry(dimensions).or_default().push(Entry {
                            name: metric.name().to_owned(),
                            unit,
                            value,
                        }),
                        None => {
                            rejected.insert(metric.name().to_owned());
                        }
                    };
                match metric.data() {
                    AggregatedMetrics::F64(data) => data_points(data, &mut push),
                    AggregatedMetrics::U64(data) => data_points(data, &mut push),
                    AggregatedMetrics::I64(data) => data_points(data, &mut push),
                }
            }
        }
        for name in rejected {
            // Sin los valores: podrían ser datos recibidos.
            tracing::warn!(
                metric = %name,
                "Métrica con atributos no admitidos por CloudWatch EMF; se descarta el punto"
            );
        }

        let mut output = String::new();
        for (dimensions, entries) in groups {
            for chunk in documents(entries) {
                let document = self.document(&properties, &dimensions, chunk, timestamp_ms);
                output.push_str(&document.to_string());
                output.push('\n');
            }
        }
        output
    }

    fn document(
        &self,
        properties: &[(String, String)],
        dimensions: &[(String, String)],
        entries: Vec<Entry>,
        timestamp_ms: u64,
    ) -> Value {
        let mut root = Map::new();
        // Orden de inserción: las dimensiones y los valores prevalecen sobre el recurso.
        for (key, value) in properties.iter().chain(dimensions) {
            root.insert(key.clone(), Value::String(value.clone()));
        }
        let mut definitions = Vec::with_capacity(entries.len());
        for entry in entries {
            let mut definition = Map::new();
            definition.insert("Name".into(), Value::String(entry.name.clone()));
            if let Some(unit) = entry.unit {
                definition.insert("Unit".into(), Value::String(unit.into()));
            }
            definitions.push(Value::Object(definition));
            root.insert(entry.name, entry.value);
        }
        let keys: Vec<&str> = dimensions.iter().map(|(key, _)| key.as_str()).collect();
        root.insert(
            "_aws".into(),
            json!({
                "Timestamp": timestamp_ms,
                "CloudWatchMetrics": [{
                    "Namespace": self.namespace,
                    "Dimensions": [keys],
                    "Metrics": definitions,
                }],
            }),
        );
        Value::Object(root)
    }
}

impl PushMetricExporter for EmfExporter {
    async fn export(&self, metrics: &ResourceMetrics) -> OTelSdkResult {
        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| {
                u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
            });
        let output = self.render(metrics, timestamp_ms);
        if output.is_empty() {
            return Ok(());
        }
        (self.sink)(output.as_bytes()).map_err(|error| {
            OTelSdkError::InternalFailure(format!("no se pudieron escribir las métricas: {error}"))
        })
    }

    fn force_flush(&self) -> OTelSdkResult {
        Ok(())
    }

    fn shutdown_with_timeout(&self, _timeout: Duration) -> OTelSdkResult {
        Ok(())
    }

    fn temporality(&self) -> Temporality {
        Temporality::Delta
    }
}

struct Entry {
    name: String,
    unit: Option<&'static str>,
    value: Value,
}

/// Reparte las métricas de un mismo conjunto de dimensiones en documentos válidos: como mucho
/// [`MAX_METRICS_PER_DOCUMENT`] y sin repetir nombre (cada valor es un campo del documento).
fn documents(entries: Vec<Entry>) -> Vec<Vec<Entry>> {
    let mut documents: Vec<Vec<Entry>> = Vec::new();
    for entry in entries {
        let fits = documents.iter_mut().find(|document| {
            document.len() < MAX_METRICS_PER_DOCUMENT
                && document.iter().all(|other| other.name != entry.name)
        });
        match fits {
            Some(document) => document.push(entry),
            None => documents.push(vec![entry]),
        }
    }
    documents
}

/// Atributos del recurso que acompañan a cada documento, salvo los del propio SDK.
fn resource_properties(resource: &Resource) -> Vec<(String, String)> {
    resource
        .iter()
        .filter(|(key, _)| !key.as_str().starts_with("telemetry.sdk."))
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

/// Dimensiones ordenadas por clave, o `None` si CloudWatch rechazaría el documento entero.
fn dimensions(attributes: Vec<&KeyValue>) -> Option<Vec<(String, String)>> {
    if attributes.len() > MAX_DIMENSIONS {
        return None;
    }
    let mut dimensions: Vec<(String, String)> = attributes
        .into_iter()
        .map(|attribute| (attribute.key.to_string(), attribute.value.to_string()))
        .collect();
    let valid = dimensions.iter().all(|(key, value)| {
        printable_ascii(key, 250) && !key.starts_with(':') && printable_ascii(value, 1024)
    });
    if !valid {
        return None;
    }
    dimensions.sort();
    Some(dimensions)
}

/// Restricción de CloudWatch para nombres y valores: ASCII imprimible, no vacío ni solo espacios.
pub(crate) fn printable_ascii(text: &str, max_len: usize) -> bool {
    !text.trim().is_empty()
        && text.len() <= max_len
        && text.bytes().all(|byte| (0x20..=0x7e).contains(&byte))
}

/// Valor numérico de un punto. CloudWatch no admite NaN ni infinitos.
trait Measurement: Copy {
    fn to_json(self) -> Option<Value>;
    fn to_f64(self) -> f64;
}

impl Measurement for f64 {
    fn to_json(self) -> Option<Value> {
        serde_json::Number::from_f64(self).map(Value::Number)
    }
    fn to_f64(self) -> f64 {
        self
    }
}

impl Measurement for u64 {
    fn to_json(self) -> Option<Value> {
        Some(self.into())
    }
    #[allow(clippy::cast_precision_loss)]
    fn to_f64(self) -> f64 {
        self as f64
    }
}

impl Measurement for i64 {
    fn to_json(self) -> Option<Value> {
        Some(self.into())
    }
    #[allow(clippy::cast_precision_loss)]
    fn to_f64(self) -> f64 {
        self as f64
    }
}

fn data_points<T: Measurement>(data: &MetricData<T>, push: &mut impl FnMut(Vec<&KeyValue>, Value)) {
    match data {
        MetricData::Gauge(gauge) => {
            for point in gauge.data_points() {
                if let Some(value) = point.value().to_json() {
                    push(point.attributes().collect(), value);
                }
            }
        }
        MetricData::Sum(sum) => {
            for point in sum.data_points() {
                if let Some(value) = point.value().to_json() {
                    push(point.attributes().collect(), value);
                }
            }
        }
        MetricData::Histogram(histogram) => {
            for point in histogram.data_points() {
                if let Some(value) =
                    statistics(point.count(), point.sum(), point.min(), point.max())
                {
                    push(point.attributes().collect(), value);
                }
            }
        }
        MetricData::ExponentialHistogram(histogram) => {
            for point in histogram.data_points() {
                let count = u64::try_from(point.count()).unwrap_or(u64::MAX);
                if let Some(value) = statistics(count, point.sum(), point.min(), point.max()) {
                    push(point.attributes().collect(), value);
                }
            }
        }
    }
}

/// Conjunto estadístico de un histograma, como lo publica el exportador `awsemf` de AWS.
///
/// El SDK registra mínimo y máximo por defecto y wx-api no lo desactiva; si faltaran, se usa la
/// media para no publicar un conjunto incompleto, que CloudWatch rechazaría.
fn statistics<T: Measurement>(count: u64, sum: T, min: Option<T>, max: Option<T>) -> Option<Value> {
    if count == 0 {
        return None;
    }
    let sum = sum.to_f64();
    #[allow(clippy::cast_precision_loss)]
    let mean = sum / count as f64;
    let min = min.map_or(mean, Measurement::to_f64);
    let max = max.map_or(mean, Measurement::to_f64);
    if ![sum, min, max].iter().all(|value| value.is_finite()) {
        return None;
    }
    Some(json!({ "Count": count, "Sum": sum, "Min": min, "Max": max }))
}

/// Unidad de CloudWatch equivalente a la unidad UCUM de OpenTelemetry. Los recuentos
/// (`{user}`) son `Count`; una unidad sin equivalente se omite (CloudWatch usa `None`).
fn cloudwatch_unit(unit: &str) -> Option<&'static str> {
    match unit {
        "s" => Some("Seconds"),
        "ms" => Some("Milliseconds"),
        "us" => Some("Microseconds"),
        "By" => Some("Bytes"),
        "%" => Some("Percent"),
        unit if unit.starts_with('{') && unit.ends_with('}') => Some("Count"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use opentelemetry::metrics::MeterProvider as _;
    use opentelemetry_sdk::metrics::{PeriodicReader, SdkMeterProvider};

    use super::*;

    /// Proveedor con el exportador EMF escribiendo en memoria y un intervalo que nunca vence.
    fn provider() -> (SdkMeterProvider, Arc<Mutex<Vec<u8>>>) {
        let written = Arc::new(Mutex::new(Vec::new()));
        let sink = {
            let written = written.clone();
            Box::new(move |bytes: &[u8]| {
                written.lock().unwrap().extend_from_slice(bytes);
                Ok(())
            })
        };
        let reader = PeriodicReader::builder(EmfExporter::new("api".into(), sink))
            .with_interval(Duration::from_secs(3600))
            .build();
        let resource = Resource::builder_empty()
            .with_attributes([
                KeyValue::new("service.name", "api"),
                KeyValue::new("service.instance.id", "instancia-1"),
                KeyValue::new("faas.instance", "2026/11/22/[$LATEST]abc"),
                KeyValue::new("telemetry.sdk.language", "rust"),
            ])
            .build();
        let provider = SdkMeterProvider::builder()
            .with_reader(reader)
            .with_resource(resource)
            .build();
        (provider, written)
    }

    /// Documentos escritos desde la llamada anterior.
    fn flush(provider: &SdkMeterProvider, written: &Mutex<Vec<u8>>) -> Vec<Value> {
        provider.force_flush().unwrap();
        let bytes = std::mem::take(&mut *written.lock().unwrap());
        String::from_utf8(bytes)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn directive(document: &Value) -> &Value {
        &document["_aws"]["CloudWatchMetrics"][0]
    }

    #[test]
    fn counters_become_metrics_whose_dimensions_are_only_their_attributes() {
        let (provider, written) = provider();
        let counter = provider
            .meter("users")
            .u64_counter("users.provisioned")
            .with_unit("{user}")
            .build();
        counter.add(2, &[KeyValue::new("source", "jwt")]);

        let documents = flush(&provider, &written);
        assert_eq!(documents.len(), 1, "{documents:?}");
        let document = &documents[0];
        assert_eq!(document["users.provisioned"], 2);
        assert_eq!(document["source"], "jwt");
        assert!(document["_aws"]["Timestamp"].as_u64().unwrap() > 0);
        let directive = directive(document);
        assert_eq!(directive["Namespace"], "api");
        assert_eq!(directive["Dimensions"], json!([["source"]]));
        assert_eq!(
            directive["Metrics"],
            json!([{ "Name": "users.provisioned", "Unit": "Count" }])
        );
        // El recurso viaja como campos consultables, nunca como dimensiones.
        assert_eq!(document["service.instance.id"], "instancia-1");
        assert_eq!(document["faas.instance"], "2026/11/22/[$LATEST]abc");
        assert!(document.get("telemetry.sdk.language").is_none());
    }

    #[test]
    fn each_export_carries_only_what_happened_since_the_previous_one() {
        let (provider, written) = provider();
        let counter = provider.meter("users").u64_counter("hechos").build();
        counter.add(2, &[]);
        assert_eq!(flush(&provider, &written)[0]["hechos"], 2);

        counter.add(3, &[]);
        let documents = flush(&provider, &written);
        assert_eq!(documents[0]["hechos"], 3, "temporalidad delta");

        assert!(
            flush(&provider, &written).is_empty(),
            "sin mediciones nuevas no se escribe nada"
        );
    }

    #[test]
    fn histograms_become_statistic_sets() {
        let (provider, written) = provider();
        let histogram = provider
            .meter("wx-api")
            .f64_histogram("http.server.request.duration")
            .with_unit("s")
            .build();
        for seconds in [0.1, 0.4, 0.25] {
            histogram.record(seconds, &[KeyValue::new("http.response.status_code", 200)]);
        }

        let document = &flush(&provider, &written)[0];
        let statistics = &document["http.server.request.duration"];
        assert_eq!(statistics["Count"], 3);
        assert!((statistics["Sum"].as_f64().unwrap() - 0.75).abs() < 1e-9);
        assert_eq!(statistics["Min"], 0.1);
        assert_eq!(statistics["Max"], 0.4);
        // Las dimensiones de CloudWatch son siempre texto.
        assert_eq!(document["http.response.status_code"], "200");
        assert_eq!(
            directive(document)["Metrics"][0]["Unit"],
            "Seconds",
            "{document}"
        );
    }

    #[test]
    fn each_attribute_set_gets_its_own_document() {
        let (provider, written) = provider();
        let meter = provider.meter("orders");
        let counter = meter.u64_counter("orders.placed").build();
        counter.add(1, &[KeyValue::new("channel", "web")]);
        counter.add(4, &[KeyValue::new("channel", "app")]);
        meter.u64_counter("orders.exported").build().add(1, &[]);

        let documents = flush(&provider, &written);
        assert_eq!(documents.len(), 3, "{documents:?}");
        let by_channel = |channel: &str| {
            documents
                .iter()
                .find(|document| document["channel"] == channel)
                .unwrap()
        };
        assert_eq!(by_channel("web")["orders.placed"], 1);
        assert_eq!(by_channel("app")["orders.placed"], 4);
        let without_attributes = documents
            .iter()
            .find(|document| document.get("orders.exported").is_some())
            .unwrap();
        assert_eq!(directive(without_attributes)["Dimensions"], json!([[]]));
    }

    #[test]
    fn documents_respect_the_metric_limit() {
        let (provider, written) = provider();
        let meter = provider.meter("muchas");
        for index in 0..150 {
            meter.u64_counter(format!("m{index}")).build().add(1, &[]);
        }

        let documents = flush(&provider, &written);
        let counts: Vec<usize> = documents
            .iter()
            .map(|document| directive(document)["Metrics"].as_array().unwrap().len())
            .collect();
        assert_eq!(counts.iter().sum::<usize>(), 150);
        assert!(
            counts
                .iter()
                .all(|count| *count <= MAX_METRICS_PER_DOCUMENT)
        );
    }

    #[test]
    fn points_cloudwatch_would_reject_are_dropped_without_losing_the_rest() {
        let (provider, written) = provider();
        let counter = provider.meter("prueba").u64_counter("hechos").build();
        counter.add(1, &[KeyValue::new("motivo", "")]);
        counter.add(1, &[KeyValue::new("motivo", "señal")]);
        counter.add(5, &[KeyValue::new("motivo", "valido")]);

        let documents = flush(&provider, &written);
        assert_eq!(documents.len(), 1, "{documents:?}");
        assert_eq!(documents[0]["motivo"], "valido");
        assert_eq!(documents[0]["hechos"], 5);
    }

    #[test]
    fn units_map_to_cloudwatch_units() {
        for (otel, cloudwatch) in [
            ("s", Some("Seconds")),
            ("ms", Some("Milliseconds")),
            ("By", Some("Bytes")),
            ("{request}", Some("Count")),
            ("1", None),
            ("", None),
        ] {
            assert_eq!(cloudwatch_unit(otel), cloudwatch, "{otel}");
        }
    }

    #[test]
    fn statistics_skip_values_cloudwatch_does_not_accept() {
        assert_eq!(statistics(0, 0.0, None, None), None);
        assert_eq!(statistics(1, f64::NAN, None, None), None);
        assert_eq!(
            statistics(2, 3.0, None, None),
            Some(json!({ "Count": 2, "Sum": 3.0, "Min": 1.5, "Max": 1.5 }))
        );
    }
}
