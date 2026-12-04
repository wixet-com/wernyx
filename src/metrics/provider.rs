//! OpenTelemetry provider for the `otel` feature, with an OTLP/HTTP (protobuf) or
//! CloudWatch EMF exporter depending on `OTEL_METRICS_EXPORTER`.

use std::time::Duration;

use opentelemetry::KeyValue;
use opentelemetry_otlp::MetricExporter;
use opentelemetry_sdk::{Resource, metrics::SdkMeterProvider};

use crate::error::{ConfigError, ensure_config};

pub(crate) const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

/// Maximum wait for the export at the end of a Lambda invocation. With a local collector it takes
/// around one millisecond; the limit keeps a down destination from holding up every invocation.
#[cfg(feature = "runtime-lambda")]
pub(crate) const FLUSH_TIMEOUT: Duration = Duration::from_secs(2);

/// Globally installed provider; [`MetricsProvider::shutdown`] exports whatever is pending.
pub(crate) struct MetricsProvider(SdkMeterProvider);

/// Exporter chosen with `OTEL_METRICS_EXPORTER`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Exporter {
    /// OTLP/HTTP to a collector or backend (default).
    Otlp,
    /// CloudWatch EMF on stdout (see [`super::emf`]).
    Emf,
}

impl Exporter {
    /// Single selection: an unknown value or a list stops startup, with no fallback.
    fn parse(value: &str) -> Result<Self, ConfigError> {
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "otlp" => Ok(Self::Otlp),
            "emf" => Ok(Self::Emf),
            _ => Err(ConfigError::of(
                "OTEL_METRICS_EXPORTER",
                "OTEL_METRICS_EXPORTER must be otlp or emf; to disable exporting, use OTEL_SDK_DISABLED=true",
            )),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Otlp => "otlp",
            Self::Emf => "emf",
        }
    }
}

/// Installs the global metrics provider for `resource` (see [`crate::telemetry`], which
/// handles `OTEL_SDK_DISABLED` and `OTEL_SERVICE_NAME`).
///
/// `OTEL_METRICS_EXPORTER` chooses `otlp` (default) or `emf`. With OTLP, the destination,
/// headers, timeout and temporality come from the standard `OTEL_EXPORTER_OTLP_*` variables;
/// EMF always uses delta temporality and `service` as the CloudWatch namespace. The interval
/// comes from `OTEL_METRIC_EXPORT_INTERVAL`. In Lambda, metrics are also exported at the end
/// of each invocation (see [`MetricsProvider::flusher`]).
pub(crate) fn init(resource: Resource, service: &str) -> Result<MetricsProvider, ConfigError> {
    let exporter = Exporter::parse(&std::env::var("OTEL_METRICS_EXPORTER").unwrap_or_default())?;
    let builder = SdkMeterProvider::builder().with_resource(resource);
    let provider = match exporter {
        Exporter::Otlp => {
            // Headers may carry backend keys: neither the destination nor the exporter's
            // detailed error is logged.
            let otlp = MetricExporter::builder().with_http().build().map_err(|_| {
                ConfigError::new("Invalid OTLP configuration in OTEL_EXPORTER_OTLP_*")
            })?;
            builder.with_periodic_exporter(otlp).build()
        }
        Exporter::Emf => {
            ensure_config!(
                super::emf::printable_ascii(service, 255),
                "OTEL_SERVICE_NAME",
                "With OTEL_METRICS_EXPORTER=emf, OTEL_SERVICE_NAME is the CloudWatch namespace: \
                 up to 255 printable ASCII characters"
            );
            builder
                .with_periodic_exporter(super::emf::EmfExporter::stdout(service.to_owned()))
                .build()
        }
    };
    opentelemetry::global::set_meter_provider(provider.clone());
    tracing::info!(
        service,
        exporter = exporter.name(),
        "OpenTelemetry metrics enabled"
    );
    Ok(MetricsProvider(provider))
}

/// Process resource: what is declared in `OTEL_SERVICE_NAME` and `OTEL_RESOURCE_ATTRIBUTES`, plus
/// the attributes from [`default_attributes`] that were not declared.
pub(crate) fn resource(lambda: bool) -> Resource {
    let declared = Resource::builder().build();
    let missing: Vec<_> = default_attributes(lambda, |name| std::env::var(name).ok())
        .into_iter()
        .filter(|attribute| declared.get(&attribute.key).is_none())
        .collect();
    Resource::builder().with_attributes(missing).build()
}

/// `service.instance.id` unique per process and, in Lambda, the description of the environment.
///
/// Each container or Lambda environment accumulates its own counters: without an identifier,
/// several processes would write to the same series and the backend would see jumps and resets.
fn default_attributes(lambda: bool, env: impl Fn(&str) -> Option<String>) -> Vec<KeyValue> {
    let mut attributes = vec![KeyValue::new(
        "service.instance.id",
        uuid::Uuid::new_v4().to_string(),
    )];
    if lambda {
        attributes.extend(lambda_attributes(env));
    }
    attributes
}

/// `cloud.*` and `faas.*` semantic conventions from the variables Lambda sets.
/// `faas.instance` is the environment's log stream: it lets you go from a series to its logs.
fn lambda_attributes(env: impl Fn(&str) -> Option<String>) -> Vec<KeyValue> {
    let mut attributes = vec![
        KeyValue::new("cloud.provider", "aws"),
        KeyValue::new("cloud.platform", "aws_lambda"),
    ];
    let present = |name| env(name).filter(|value: &String| !value.is_empty());
    for (key, variable) in [
        ("cloud.region", "AWS_REGION"),
        ("faas.name", "AWS_LAMBDA_FUNCTION_NAME"),
        ("faas.version", "AWS_LAMBDA_FUNCTION_VERSION"),
        ("faas.instance", "AWS_LAMBDA_LOG_STREAM_NAME"),
    ] {
        if let Some(value) = present(variable) {
            attributes.push(KeyValue::new(key, value));
        }
    }
    // Lambda gives it in MiB; the convention asks for bytes.
    if let Some(mebibytes) =
        present("AWS_LAMBDA_FUNCTION_MEMORY_SIZE").and_then(|v| v.parse::<i64>().ok())
    {
        attributes.push(KeyValue::new("faas.max_memory", mebibytes * 1024 * 1024));
    }
    attributes
}

impl MetricsProvider {
    /// Task that exports what has accumulated at the end of each Lambda invocation.
    #[cfg(feature = "runtime-lambda")]
    pub fn flusher(&self) -> crate::lambda::Flush {
        let provider = self.0.clone();
        std::sync::Arc::new(move || Box::pin(flush(provider.clone(), FLUSH_TIMEOUT)))
    }

    /// Exports pending metrics before the process exits, with a time limit.
    pub async fn shutdown(self) {
        let provider = self.0;
        let task = tokio::task::spawn_blocking(move || provider.shutdown());
        match tokio::time::timeout(SHUTDOWN_TIMEOUT, task).await {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(error))) => {
                tracing::warn!(error = %error, "Failed to export the final metrics");
            }
            Ok(Err(_)) | Err(_) => {
                tracing::warn!("Metrics exporter shutdown did not finish in time");
            }
        }
    }
}

/// Exports without waiting for the interval. The exporter is blocking: it runs off the async
/// thread and is awaited for at most `timeout`. If it does not finish, the invocation ends anyway
/// and what is pending goes out in the next export.
#[cfg(feature = "runtime-lambda")]
async fn flush(provider: SdkMeterProvider, timeout: Duration) {
    let task = tokio::task::spawn_blocking(move || provider.force_flush());
    match tokio::time::timeout(timeout, task).await {
        Ok(Ok(Ok(()))) => {}
        // Without the detail: it may include the exporter's destination.
        Ok(Ok(Err(_))) => tracing::warn!("Failed to export the invocation metrics"),
        Ok(Err(_)) | Err(_) => {
            tracing::warn!("Invocation metrics export did not finish in time");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(attributes: &[KeyValue], key: &str) -> Option<String> {
        attributes
            .iter()
            .find(|attribute| attribute.key.as_str() == key)
            .map(|attribute| attribute.value.to_string())
    }

    #[test]
    fn exporter_selection_is_explicit_and_closed() {
        assert_eq!(Exporter::parse("").unwrap(), Exporter::Otlp);
        assert_eq!(Exporter::parse(" OTLP ").unwrap(), Exporter::Otlp);
        assert_eq!(Exporter::parse("emf").unwrap(), Exporter::Emf);
        for invalid in ["none", "console", "otlp,emf", "prometheus"] {
            assert!(Exporter::parse(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn every_process_gets_its_own_instance_id() {
        let first = default_attributes(false, |_| None);
        let second = default_attributes(false, |_| None);
        let id = value(&first, "service.instance.id").unwrap();
        assert!(uuid::Uuid::parse_str(&id).is_ok());
        assert_ne!(Some(id), value(&second, "service.instance.id"));
    }

    #[test]
    fn lambda_environment_is_described_with_semantic_conventions() {
        let env = |name: &str| {
            Some(
                match name {
                    "AWS_REGION" => "eu-west-1",
                    "AWS_LAMBDA_FUNCTION_NAME" => "api",
                    "AWS_LAMBDA_FUNCTION_VERSION" => "$LATEST",
                    "AWS_LAMBDA_LOG_STREAM_NAME" => "2026/11/22/[$LATEST]abc",
                    "AWS_LAMBDA_FUNCTION_MEMORY_SIZE" => "512",
                    _ => return None,
                }
                .to_owned(),
            )
        };
        let attributes = lambda_attributes(env);
        for (key, expected) in [
            ("cloud.provider", "aws"),
            ("cloud.platform", "aws_lambda"),
            ("cloud.region", "eu-west-1"),
            ("faas.name", "api"),
            ("faas.version", "$LATEST"),
            ("faas.instance", "2026/11/22/[$LATEST]abc"),
            ("faas.max_memory", "536870912"),
        ] {
            assert_eq!(value(&attributes, key).as_deref(), Some(expected), "{key}");
        }
        // Missing or empty variables produce no attributes.
        let attributes = lambda_attributes(|name| (name == "AWS_REGION").then(String::new));
        assert_eq!(attributes.len(), 2);
    }

    #[cfg(feature = "runtime-lambda")]
    mod lambda {
        use std::{
            sync::{
                Arc,
                atomic::{AtomicBool, Ordering},
            },
            time::Instant,
        };

        use opentelemetry::metrics::MeterProvider as _;
        use opentelemetry_sdk::{
            error::OTelSdkResult,
            metrics::{
                InMemoryMetricExporter, PeriodicReader, Temporality, data::ResourceMetrics,
                exporter::PushMetricExporter,
            },
        };

        use super::super::*;

        /// Periodic interval much longer than the test: only the explicit flush exports.
        const NEVER: Duration = Duration::from_secs(3600);

        fn provider_with<E: PushMetricExporter>(exporter: E) -> SdkMeterProvider {
            let reader = PeriodicReader::builder(exporter)
                .with_interval(NEVER)
                .build();
            SdkMeterProvider::builder().with_reader(reader).build()
        }

        #[tokio::test]
        async fn flush_exports_without_waiting_for_the_interval() {
            let exporter = InMemoryMetricExporter::default();
            let provider = provider_with(exporter.clone());
            provider
                .meter("test")
                .u64_counter("test.events")
                .build()
                .add(1, &[]);

            let hook = MetricsProvider(provider).flusher();
            hook().await;

            let exported = exporter.get_finished_metrics().unwrap();
            assert!(
                exported
                    .iter()
                    .any(|resource| format!("{resource:?}").contains("test.events")),
                "the invocation flush must export what was accumulated"
            );
        }

        /// Exporter that does not respond in time, like a down collector.
        #[derive(Clone)]
        struct Hanging(Arc<AtomicBool>);

        impl PushMetricExporter for Hanging {
            async fn export(&self, _metrics: &ResourceMetrics) -> OTelSdkResult {
                self.0.store(true, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(1500));
                Ok(())
            }
            fn force_flush(&self) -> OTelSdkResult {
                Ok(())
            }
            fn shutdown_with_timeout(&self, _timeout: Duration) -> OTelSdkResult {
                Ok(())
            }
            fn temporality(&self) -> Temporality {
                Temporality::Cumulative
            }
        }

        #[tokio::test]
        async fn flush_waits_at_most_its_timeout() {
            let started_export = Arc::new(AtomicBool::new(false));
            let provider = provider_with(Hanging(started_export.clone()));
            provider
                .meter("test")
                .u64_counter("test.events")
                .build()
                .add(1, &[]);

            let started = Instant::now();
            flush(provider, Duration::from_millis(100)).await;

            assert!(
                started_export.load(Ordering::SeqCst),
                "must attempt to export"
            );
            assert!(
                started.elapsed() < Duration::from_millis(1000),
                "a down destination must not hold up the invocation: {:?}",
                started.elapsed()
            );
        }
    }
}
