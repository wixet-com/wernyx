//! CloudWatch Embedded Metric Format (EMF) exporter, selected with `OTEL_METRICS_EXPORTER=emf`.
//!
//! Writes each export as JSON lines to stdout. On Lambda, CloudWatch Logs receives stdout and
//! extracts the metrics with no collector, network or wait. Outside Lambda the CloudWatch agent
//! is required to extract them; AWS recommends OTLP in containers.
//!
//! Formato: <https://docs.aws.amazon.com/AmazonCloudWatch/latest/monitoring/CloudWatch_Embedded_Metric_Format_Specification.html>.
//! The choices the format leaves open follow the `awsemf` exporter of the AWS collector, so that
//! switching from one path to the other does not change the meaning of the series:
//!
//! - Delta temporality: each document carries what happened since the previous export.
//! - Counters and gauges: a single number. Histograms: `Count`/`Sum`/`Min`/`Max` statistic set
//!   (no percentiles).
//! - Dimensions: only each metric's own attributes. In CloudWatch every combination of
//!   dimensions is a billed metric: resource attributes (`service.instance.id`, `faas.*`)
//!   change with each environment and go as log fields, queryable with Logs Insights, never as
//!   dimensions.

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

/// Limit on metric definitions per document imposed by CloudWatch.
const MAX_METRICS_PER_DOCUMENT: usize = 100;
/// Limit on dimensions per set imposed by CloudWatch.
const MAX_DIMENSIONS: usize = 30;

/// Destination of the lines: stdout in production, memory in tests.
type Sink = Box<dyn Fn(&[u8]) -> std::io::Result<()> + Send + Sync>;

pub(crate) struct EmfExporter {
    namespace: String,
    sink: Sink,
}

impl EmfExporter {
    /// Exporter that writes to stdout with the given CloudWatch namespace.
    pub fn stdout(namespace: String) -> Self {
        Self::new(
            namespace,
            Box::new(|bytes| {
                // A single lock per export: the lines are not interleaved with the logs.
                let mut stdout = std::io::stdout().lock();
                stdout.write_all(bytes)?;
                stdout.flush()
            }),
        )
    }

    fn new(namespace: String, sink: Sink) -> Self {
        Self { namespace, sink }
    }

    /// EMF documents of one export, one per line.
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
            // Without the values: they could be received data.
            tracing::warn!(
                metric = %name,
                "Metric with attributes not supported by CloudWatch EMF; dropping the data point"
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
        // Insertion order: dimensions and values take precedence over the resource.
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
            OTelSdkError::InternalFailure(format!("failed to write the metrics: {error}"))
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

/// Splits the metrics of a single dimension set into valid documents: at most
/// [`MAX_METRICS_PER_DOCUMENT`] each and no repeated name (each value is a document field).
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

/// Resource attributes that accompany each document, except the SDK's own.
fn resource_properties(resource: &Resource) -> Vec<(String, String)> {
    resource
        .iter()
        .filter(|(key, _)| !key.as_str().starts_with("telemetry.sdk."))
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

/// Dimensions sorted by key, or `None` if CloudWatch would reject the whole document.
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

/// CloudWatch restriction for names and values: printable ASCII, non-empty, not only spaces.
pub(crate) fn printable_ascii(text: &str, max_len: usize) -> bool {
    !text.trim().is_empty()
        && text.len() <= max_len
        && text.bytes().all(|byte| (0x20..=0x7e).contains(&byte))
}

/// Numeric value of a point. CloudWatch does not accept NaN or infinities.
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

/// Statistic set of a histogram, as published by the AWS `awsemf` exporter.
///
/// The SDK records minimum and maximum by default and wernyx does not disable it; if they were
/// missing, the mean is used so as not to publish an incomplete set, which CloudWatch would
/// reject.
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

/// CloudWatch unit equivalent to the OpenTelemetry UCUM unit. Counts (`{user}`) are `Count`; a
/// unit with no equivalent is omitted (CloudWatch uses `None`).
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

    /// Provider with the EMF exporter writing to memory and an interval that never elapses.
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

    /// Documents written since the previous call.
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
        // The resource goes as queryable fields, never as dimensions.
        assert_eq!(document["service.instance.id"], "instancia-1");
        assert_eq!(document["faas.instance"], "2026/11/22/[$LATEST]abc");
        assert!(document.get("telemetry.sdk.language").is_none());
    }

    #[test]
    fn each_export_carries_only_what_happened_since_the_previous_one() {
        let (provider, written) = provider();
        let counter = provider.meter("users").u64_counter("events").build();
        counter.add(2, &[]);
        assert_eq!(flush(&provider, &written)[0]["events"], 2);

        counter.add(3, &[]);
        let documents = flush(&provider, &written);
        assert_eq!(documents[0]["events"], 3, "delta temporality");

        assert!(
            flush(&provider, &written).is_empty(),
            "nothing is written without new measurements"
        );
    }

    #[test]
    fn histograms_become_statistic_sets() {
        let (provider, written) = provider();
        let histogram = provider
            .meter("wernyx")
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
        // CloudWatch dimensions are always text.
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
        let counter = provider.meter("test").u64_counter("events").build();
        counter.add(1, &[KeyValue::new("reason", "")]);
        counter.add(1, &[KeyValue::new("reason", "señal")]);
        counter.add(5, &[KeyValue::new("reason", "valid")]);

        let documents = flush(&provider, &written);
        assert_eq!(documents.len(), 1, "{documents:?}");
        assert_eq!(documents[0]["reason"], "valid");
        assert_eq!(documents[0]["events"], 5);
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
