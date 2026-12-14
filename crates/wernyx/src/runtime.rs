//! Runtime selection at startup: HTTP server or AWS Lambda.
//!
//! Features only add capabilities: the HTTP server is always compiled and
//! `runtime-lambda` adds Lambda. Which one is used is decided at each startup:
//!
//! 1. `WERNYX_RUNTIME=http|lambda`, if set.
//! 2. Otherwise, Lambda when `AWS_LAMBDA_RUNTIME_API` exists, which Lambda (and `cargo lambda watch`)
//!    always sets; the HTTP server otherwise.
//!
//! Choosing Lambda without having compiled `runtime-lambda` stops startup: it never silently
//! falls back to HTTP. `WERNYX_RUNTIME=http` is for Lambda Web Adapter, which runs an HTTP server
//! inside Lambda with `AWS_LAMBDA_RUNTIME_API` present.

use crate::{configuration::optional, error::ConfigError, server};

/// Runtime chosen for this process.
pub(crate) enum Runtime {
    /// HTTP server with graceful shutdown.
    Http(server::Settings),
    /// API Gateway HTTP API v2 invocations.
    #[cfg(feature = "runtime-lambda")]
    Lambda,
}

impl Runtime {
    /// Reads the selection and, for HTTP only, `PORT` and `SHUTDOWN_TIMEOUT_SECONDS`.
    pub fn from_env() -> Result<Self, ConfigError> {
        let explicit = optional("WERNYX_RUNTIME")?;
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

    /// Whether it runs in Lambda: decides the `cloud.*`/`faas.*` metric attributes.
    pub fn is_lambda(&self) -> bool {
        match self {
            Self::Http(_) => false,
            #[cfg(feature = "runtime-lambda")]
            Self::Lambda => true,
        }
    }

    /// Whether the state metrics (in-flight requests and pool) are registered.
    ///
    /// Not in Lambda. Export happens after responding, when in-flight requests are
    /// always 0, and the pool of each short-lived environment says little. They would only add
    /// log lines and billed metrics on every invocation. Business metrics and HTTP
    /// duration are recorded the same way in both runtimes.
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

/// Pure selection, without reading the environment.
fn select(explicit: Option<&str>, lambda_api: bool) -> Result<Kind, ConfigError> {
    match explicit {
        Some("http") => Ok(Kind::Http),
        Some("lambda") => {
            lambda("WERNYX_RUNTIME=lambda requires building with --features runtime-lambda")
        }
        Some(_) => Err(ConfigError::of(
            "WERNYX_RUNTIME",
            "WERNYX_RUNTIME must be http or lambda; if unset, it is detected from AWS_LAMBDA_RUNTIME_API",
        )),
        None if lambda_api => lambda(
            "AWS Lambda detected (AWS_LAMBDA_RUNTIME_API), but the binary does not include \
             runtime-lambda: build with --features runtime-lambda, or set WERNYX_RUNTIME=http to \
             serve HTTP inside Lambda (Lambda Web Adapter)",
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
    Err(ConfigError::of("WERNYX_RUNTIME", not_compiled))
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
        // Lambda Web Adapter: HTTP server inside Lambda.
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
                    "WERNYX_RUNTIME must be http or lambda; if unset, it is detected from \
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
