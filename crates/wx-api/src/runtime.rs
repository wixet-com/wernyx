//! Selección del runtime al arrancar: servidor HTTP o AWS Lambda.
//!
//! Las features solo añaden capacidades: el servidor HTTP se compila siempre y
//! `runtime-lambda` añade Lambda. Cuál se usa se decide en cada arranque:
//!
//! 1. `WX_RUNTIME=http|lambda`, si está definida.
//! 2. Si no, Lambda cuando existe `AWS_LAMBDA_RUNTIME_API`, que Lambda (y `cargo lambda watch`)
//!    define siempre; servidor HTTP en otro caso.
//!
//! Elegir Lambda sin haber compilado `runtime-lambda` detiene el arranque: nunca se cae a HTTP
//! en silencio. `WX_RUNTIME=http` sirve para Lambda Web Adapter, que ejecuta un servidor HTTP
//! dentro de Lambda con `AWS_LAMBDA_RUNTIME_API` presente.

use crate::{configuration::optional, error::ConfigError, server};

/// Runtime elegido para este proceso.
pub(crate) enum Runtime {
    /// Servidor HTTP con parada ordenada.
    Http(server::Settings),
    /// Invocaciones de API Gateway HTTP API v2.
    #[cfg(feature = "runtime-lambda")]
    Lambda,
}

impl Runtime {
    /// Lee la selección y, solo para HTTP, `PORT` y `SHUTDOWN_TIMEOUT_SECONDS`.
    pub fn from_env() -> Result<Self, ConfigError> {
        let explicit = optional("WX_RUNTIME")?;
        let lambda_api = optional("AWS_LAMBDA_RUNTIME_API")?.is_some();
        match select(explicit.as_deref(), lambda_api)? {
            Kind::Http => Ok(Self::Http(server::Settings::from_env()?)),
            #[cfg(feature = "runtime-lambda")]
            Kind::Lambda => Ok(Self::Lambda),
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Http(_) => "http",
            #[cfg(feature = "runtime-lambda")]
            Self::Lambda => "lambda",
        }
    }

    /// Si se ejecuta en Lambda: decide los atributos `cloud.*`/`faas.*` de las métricas.
    pub fn is_lambda(&self) -> bool {
        match self {
            Self::Http(_) => false,
            #[cfg(feature = "runtime-lambda")]
            Self::Lambda => true,
        }
    }

    /// Si se registran las métricas de estado (peticiones en curso y pool).
    ///
    /// En Lambda no. El envío ocurre después de responder, cuando las peticiones en curso
    /// valen siempre 0, y el pool de cada entorno de vida corta dice poco. Solo añadirían
    /// líneas de log y métricas facturadas en cada invocación. Las métricas de negocio y la
    /// duración HTTP se registran igual en ambos runtimes.
    pub fn state_metrics(&self) -> bool {
        !self.is_lambda()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Http,
    #[cfg(feature = "runtime-lambda")]
    Lambda,
}

/// Selección pura, sin leer el entorno.
fn select(explicit: Option<&str>, lambda_api: bool) -> Result<Kind, ConfigError> {
    match explicit {
        Some("http") => Ok(Kind::Http),
        Some("lambda") => {
            lambda("WX_RUNTIME=lambda requiere compilar con --features runtime-lambda")
        }
        Some(_) => Err(ConfigError::of(
            "WX_RUNTIME",
            "WX_RUNTIME debe ser http o lambda; sin definir, se detecta por AWS_LAMBDA_RUNTIME_API",
        )),
        None if lambda_api => lambda(
            "Detectado AWS Lambda (AWS_LAMBDA_RUNTIME_API), pero el binario no incluye \
             runtime-lambda: compilar con --features runtime-lambda, o definir WX_RUNTIME=http \
             para servir HTTP dentro de Lambda (Lambda Web Adapter)",
        ),
        None => Ok(Kind::Http),
    }
}

#[cfg(feature = "runtime-lambda")]
fn lambda(_not_compiled: &'static str) -> Result<Kind, ConfigError> {
    Ok(Kind::Lambda)
}

#[cfg(not(feature = "runtime-lambda"))]
fn lambda(not_compiled: &'static str) -> Result<Kind, ConfigError> {
    Err(ConfigError::of("WX_RUNTIME", not_compiled))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_explicit_choice_lambda_is_detected_by_its_runtime_api() {
        assert_eq!(select(None, false).unwrap(), Kind::Http);
        let detected = select(None, true);
        #[cfg(feature = "runtime-lambda")]
        assert_eq!(detected.unwrap(), Kind::Lambda);
        #[cfg(not(feature = "runtime-lambda"))]
        assert!(
            detected
                .unwrap_err()
                .to_string()
                .contains("--features runtime-lambda")
        );
    }

    #[test]
    fn explicit_choice_overrides_detection() {
        // Lambda Web Adapter: servidor HTTP dentro de Lambda.
        assert_eq!(select(Some("http"), true).unwrap(), Kind::Http);
        let explicit = select(Some("lambda"), false);
        #[cfg(feature = "runtime-lambda")]
        assert_eq!(explicit.unwrap(), Kind::Lambda);
        #[cfg(not(feature = "runtime-lambda"))]
        assert!(
            explicit
                .unwrap_err()
                .to_string()
                .contains("--features runtime-lambda")
        );
    }

    #[test]
    fn unknown_choices_fail_without_echoing_them() {
        for invalid in ["HTTP", " http", "server", "lambda,http", "auto"] {
            for lambda_api in [false, true] {
                let error = select(Some(invalid), lambda_api).unwrap_err().to_string();
                assert_eq!(
                    error,
                    "WX_RUNTIME debe ser http o lambda; sin definir, se detecta por \
                     AWS_LAMBDA_RUNTIME_API"
                );
            }
        }
    }

    #[test]
    fn only_lambda_omits_state_metrics() {
        let http = Runtime::Http(server::Settings::default());
        assert!(http.state_metrics() && !http.is_lambda());
        #[cfg(feature = "runtime-lambda")]
        assert!(!Runtime::Lambda.state_metrics() && Runtime::Lambda.is_lambda());
    }
}
