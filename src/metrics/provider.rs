//! Proveedor OpenTelemetry de la feature `otel`, con exportador OTLP/HTTP (protobuf) o
//! CloudWatch EMF según `OTEL_METRICS_EXPORTER`.

use std::time::Duration;

use opentelemetry::KeyValue;
use opentelemetry_otlp::MetricExporter;
use opentelemetry_sdk::{Resource, metrics::SdkMeterProvider};

use crate::error::{ConfigError, ensure_config};

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

/// Espera máxima del envío al terminar una invocación de Lambda. Con un collector local tarda
/// alrededor de un milisegundo; el límite evita que un destino caído retenga cada invocación.
#[cfg(feature = "runtime-lambda")]
const FLUSH_TIMEOUT: Duration = Duration::from_secs(2);

/// Proveedor instalado globalmente; [`MetricsProvider::shutdown`] exporta lo pendiente.
pub(crate) struct MetricsProvider(SdkMeterProvider);

/// Exportador elegido con `OTEL_METRICS_EXPORTER`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Exporter {
    /// OTLP/HTTP hacia un collector o backend (por defecto).
    Otlp,
    /// CloudWatch EMF en stdout (ver [`super::emf`]).
    Emf,
}

impl Exporter {
    /// Selección única: un valor desconocido o una lista detienen el arranque, sin alternativa.
    fn parse(value: &str) -> Result<Self, ConfigError> {
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "otlp" => Ok(Self::Otlp),
            "emf" => Ok(Self::Emf),
            _ => Err(ConfigError::of(
                "OTEL_METRICS_EXPORTER",
                "OTEL_METRICS_EXPORTER debe ser otlp o emf; para no exportar, usar OTEL_SDK_DISABLED=true",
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

/// Instala el proveedor global salvo con `OTEL_SDK_DISABLED=true`.
///
/// Exige `OTEL_SERVICE_NAME`: sin él, las series se publicarían como `unknown_service`; con
/// EMF es además el namespace de CloudWatch. `OTEL_METRICS_EXPORTER` elige `otlp` (por
/// defecto) o `emf`. Con OTLP, el destino, las cabeceras, el tiempo máximo y la temporalidad se
/// leen de las variables estándar `OTEL_EXPORTER_OTLP_*`; EMF usa siempre temporalidad delta.
/// El intervalo sale de `OTEL_METRIC_EXPORT_INTERVAL`. En Lambda, además, se exporta al
/// terminar cada invocación (ver [`MetricsProvider::flusher`]).
pub(crate) fn init(lambda: bool) -> Result<Option<MetricsProvider>, ConfigError> {
    let disabled = std::env::var("OTEL_SDK_DISABLED").unwrap_or_default();
    match disabled.trim().to_ascii_lowercase().as_str() {
        "true" => {
            tracing::info!("Métricas OpenTelemetry deshabilitadas por OTEL_SDK_DISABLED");
            return Ok(None);
        }
        "" | "false" => {}
        _ => {
            return Err(ConfigError::of(
                "OTEL_SDK_DISABLED",
                "OTEL_SDK_DISABLED debe ser true o false",
            ));
        }
    }
    let service = std::env::var("OTEL_SERVICE_NAME").unwrap_or_default();
    ensure_config!(
        !service.trim().is_empty(),
        "OTEL_SERVICE_NAME",
        "Falta OTEL_SERVICE_NAME, necesaria con la feature otel"
    );
    let service = service.trim();
    let exporter = Exporter::parse(&std::env::var("OTEL_METRICS_EXPORTER").unwrap_or_default())?;
    let builder = SdkMeterProvider::builder().with_resource(resource(lambda));
    let provider = match exporter {
        Exporter::Otlp => {
            // Las cabeceras pueden contener claves del backend: no se registran ni el destino
            // ni el error detallado del exportador.
            let otlp = MetricExporter::builder().with_http().build().map_err(|_| {
                ConfigError::new("Configuración OTLP inválida en OTEL_EXPORTER_OTLP_*")
            })?;
            builder.with_periodic_exporter(otlp).build()
        }
        Exporter::Emf => {
            ensure_config!(
                super::emf::printable_ascii(service, 255),
                "OTEL_SERVICE_NAME",
                "Con OTEL_METRICS_EXPORTER=emf, OTEL_SERVICE_NAME es el namespace de CloudWatch: \
                 hasta 255 caracteres ASCII imprimibles"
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
        "Métricas OpenTelemetry habilitadas"
    );
    Ok(Some(MetricsProvider(provider)))
}

/// Recurso del proceso: lo declarado en `OTEL_SERVICE_NAME` y `OTEL_RESOURCE_ATTRIBUTES`, más
/// los atributos de [`default_attributes`] que no se hayan declarado.
fn resource(lambda: bool) -> Resource {
    let declared = Resource::builder().build();
    let missing: Vec<_> = default_attributes(lambda, |name| std::env::var(name).ok())
        .into_iter()
        .filter(|attribute| declared.get(&attribute.key).is_none())
        .collect();
    Resource::builder().with_attributes(missing).build()
}

/// `service.instance.id` único por proceso y, en Lambda, la descripción del entorno.
///
/// Cada contenedor o entorno de Lambda acumula sus propios contadores: sin un identificador,
/// varios procesos escribirían en la misma serie y el backend vería saltos y reinicios.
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

/// Convenciones semánticas `cloud.*` y `faas.*` a partir de las variables que define Lambda.
/// `faas.instance` es el log stream del entorno: permite ir de una serie a sus logs.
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
    // Lambda la da en MiB; la convención la pide en bytes.
    if let Some(mebibytes) =
        present("AWS_LAMBDA_FUNCTION_MEMORY_SIZE").and_then(|v| v.parse::<i64>().ok())
    {
        attributes.push(KeyValue::new("faas.max_memory", mebibytes * 1024 * 1024));
    }
    attributes
}

impl MetricsProvider {
    /// Tarea que exporta lo acumulado al terminar cada invocación de Lambda.
    #[cfg(feature = "runtime-lambda")]
    pub fn flusher(&self) -> crate::lambda::Flush {
        let provider = self.0.clone();
        std::sync::Arc::new(move || Box::pin(flush(provider.clone(), FLUSH_TIMEOUT)))
    }

    /// Exporta las métricas pendientes antes de terminar el proceso, con un límite de tiempo.
    pub async fn shutdown(self) {
        let provider = self.0;
        let task = tokio::task::spawn_blocking(move || provider.shutdown());
        match tokio::time::timeout(SHUTDOWN_TIMEOUT, task).await {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(error))) => {
                tracing::warn!(error = %error, "No se pudieron exportar las últimas métricas");
            }
            Ok(Err(_)) | Err(_) => {
                tracing::warn!("El cierre del exportador de métricas no terminó a tiempo");
            }
        }
    }
}

/// Exporta sin esperar al intervalo. El exportador es bloqueante: se ejecuta fuera del hilo
/// asíncrono y se espera como máximo `timeout`. Si no termina, la invocación acaba igualmente
/// y lo pendiente sale en el siguiente envío.
#[cfg(feature = "runtime-lambda")]
async fn flush(provider: SdkMeterProvider, timeout: Duration) {
    let task = tokio::task::spawn_blocking(move || provider.force_flush());
    match tokio::time::timeout(timeout, task).await {
        Ok(Ok(Ok(()))) => {}
        // Sin el detalle: puede incluir el destino del exportador.
        Ok(Ok(Err(_))) => tracing::warn!("No se pudieron exportar las métricas de la invocación"),
        Ok(Err(_)) | Err(_) => {
            tracing::warn!("La exportación de métricas de la invocación no terminó a tiempo");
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
        // Las variables ausentes o vacías no generan atributos.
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

        /// Intervalo periódico mucho mayor que la prueba: solo exporta el envío explícito.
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
                .meter("prueba")
                .u64_counter("prueba.hechos")
                .build()
                .add(1, &[]);

            let hook = MetricsProvider(provider).flusher();
            hook().await;

            let exported = exporter.get_finished_metrics().unwrap();
            assert!(
                exported
                    .iter()
                    .any(|resource| format!("{resource:?}").contains("prueba.hechos")),
                "el envío de la invocación debe exportar lo acumulado"
            );
        }

        /// Exportador que no responde a tiempo, como un collector caído.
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
                .meter("prueba")
                .u64_counter("prueba.hechos")
                .build()
                .add(1, &[]);

            let started = Instant::now();
            flush(provider, Duration::from_millis(100)).await;

            assert!(
                started_export.load(Ordering::SeqCst),
                "debe intentar exportar"
            );
            assert!(
                started.elapsed() < Duration::from_millis(1000),
                "un destino caído no debe retener la invocación: {:?}",
                started.elapsed()
            );
        }
    }
}
