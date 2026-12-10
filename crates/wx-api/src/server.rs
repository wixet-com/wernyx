//! HTTP server with graceful shutdown (`http` runtime, see [`crate::runtime`]).

use std::{future::IntoFuture, time::Duration};

use axum::Router;

use crate::error::ConfigError;

const DEFAULT_PORT: u16 = 3000;
const DEFAULT_SHUTDOWN_TIMEOUT_SECONDS: u64 = 30;

/// Listener configuration, read only when the runtime is HTTP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Settings {
    port: u16,
    /// Maximum time to finish in-flight requests after SIGTERM or Ctrl+C.
    shutdown_timeout: Duration,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            shutdown_timeout: Duration::from_secs(DEFAULT_SHUTDOWN_TIMEOUT_SECONDS),
        }
    }
}

impl Settings {
    pub fn from_env() -> Result<Self, ConfigError> {
        let port = match std::env::var("PORT") {
            Ok(value) => parse_port(Some(&value))?,
            Err(std::env::VarError::NotPresent) => parse_port(None)?,
            Err(_) => return Err(invalid_port()),
        };
        let shutdown_timeout = crate::configuration::seconds(
            "SHUTDOWN_TIMEOUT_SECONDS",
            DEFAULT_SHUTDOWN_TIMEOUT_SECONDS,
            1..=300,
        )?;
        Ok(Self {
            port,
            shutdown_timeout,
        })
    }
}

/// Serves `router` until SIGTERM or Ctrl+C is received, then stops accepting connections,
/// waits for in-flight requests for `shutdown_timeout` and closes the rest.
pub(crate) async fn serve(router: Router, settings: Settings) -> anyhow::Result<()> {
    let Settings {
        port,
        shutdown_timeout,
    } = settings;
    // Install the handlers before accepting traffic: an early signal is not lost.
    let signal = shutdown_signal()?;
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::UNSPECIFIED, port)).await?;
    tracing::info!(port, "HTTP server listening");

    let (trigger, triggered) = tokio::sync::oneshot::channel::<()>();
    let server = axum::serve(listener, router)
        .with_graceful_shutdown(async {
            let _ = triggered.await;
        })
        .into_future();
    tokio::pin!(server);

    tokio::select! {
        result = &mut server => return result.map_err(Into::into),
        () = signal => {}
    }
    tracing::info!(
        timeout_s = shutdown_timeout.as_secs(),
        "Shutdown signal received; waiting for in-flight requests"
    );
    let _ = trigger.send(());
    match tokio::time::timeout(shutdown_timeout, server).await {
        Ok(result) => {
            result?;
            tracing::info!("Server shut down gracefully");
        }
        Err(_) => tracing::warn!("Shutdown timeout elapsed; closing pending connections"),
    }
    Ok(())
}

fn shutdown_signal() -> anyhow::Result<impl std::future::Future<Output = ()>> {
    #[cfg(unix)]
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    Ok(async move {
        let interrupt = async {
            // If Ctrl+C cannot be listened for, keep waiting for SIGTERM instead of stopping.
            if tokio::signal::ctrl_c().await.is_err() {
                std::future::pending::<()>().await;
            }
        };
        #[cfg(unix)]
        tokio::select! {
            () = interrupt => {}
            _ = terminate.recv() => {}
        }
        #[cfg(not(unix))]
        interrupt.await;
    })
}

fn parse_port(value: Option<&str>) -> Result<u16, ConfigError> {
    let Some(value) = value else {
        return Ok(DEFAULT_PORT);
    };
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid_port());
    }
    match value.parse::<u16>() {
        Ok(port) if port != 0 => Ok(port),
        _ => Err(invalid_port()),
    }
}

fn invalid_port() -> ConfigError {
    ConfigError::of("PORT", "PORT must be an integer between 1 and 65535")
}

#[cfg(test)]
mod tests {
    use super::parse_port;

    #[test]
    fn missing_port_defaults_to_3000() {
        assert_eq!(parse_port(None).unwrap(), 3000);
    }

    #[test]
    fn accepts_custom_port_and_boundaries() {
        for (input, expected) in [("4000", 4000), ("1", 1), ("65535", 65535)] {
            assert_eq!(parse_port(Some(input)).unwrap(), expected);
        }
    }

    #[test]
    fn rejects_invalid_ports_without_echoing_input() {
        for input in ["", "0", "65536", "-1", "+3000", " 3000 ", "abc", "3000.0"] {
            let error = parse_port(Some(input)).unwrap_err().to_string();
            assert_eq!(error, "PORT must be an integer between 1 and 65535");
        }
    }
}
