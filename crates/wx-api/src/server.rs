//! Servidor HTTP con parada ordenada (solo sin `runtime-lambda`).

use std::{future::IntoFuture, time::Duration};

use axum::Router;

const DEFAULT_SHUTDOWN_TIMEOUT_SECONDS: u64 = 30;

pub fn port_from_env() -> anyhow::Result<u16> {
    match std::env::var("PORT") {
        Ok(value) => parse_port(Some(&value)),
        Err(std::env::VarError::NotPresent) => parse_port(None),
        Err(_) => anyhow::bail!("PORT debe ser un entero entre 1 y 65535"),
    }
}

/// Plazo máximo para terminar las peticiones en curso tras SIGTERM o Ctrl+C.
pub fn shutdown_timeout_from_env() -> anyhow::Result<Duration> {
    crate::configuration::seconds(
        "SHUTDOWN_TIMEOUT_SECONDS",
        DEFAULT_SHUTDOWN_TIMEOUT_SECONDS,
        1..=300,
    )
}

/// Sirve `router` hasta recibir SIGTERM o Ctrl+C y después deja de aceptar conexiones,
/// espera las peticiones en curso durante `shutdown_timeout` y cierra el resto.
pub(crate) async fn serve(
    router: Router,
    port: u16,
    shutdown_timeout: Duration,
) -> anyhow::Result<()> {
    // Instalar los manejadores antes de aceptar tráfico: una señal temprana no se pierde.
    let signal = shutdown_signal()?;
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::UNSPECIFIED, port)).await?;
    tracing::info!(port, "Servidor HTTP escuchando");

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
        "Señal de parada recibida; esperando peticiones en curso"
    );
    let _ = trigger.send(());
    match tokio::time::timeout(shutdown_timeout, server).await {
        Ok(result) => {
            result?;
            tracing::info!("Servidor detenido ordenadamente");
        }
        Err(_) => tracing::warn!("Plazo de parada agotado; se cierran las conexiones pendientes"),
    }
    Ok(())
}

fn shutdown_signal() -> anyhow::Result<impl std::future::Future<Output = ()>> {
    #[cfg(unix)]
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    Ok(async move {
        let interrupt = async {
            // Si Ctrl+C no puede escucharse, seguir esperando SIGTERM en lugar de parar.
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

fn parse_port(value: Option<&str>) -> anyhow::Result<u16> {
    let Some(value) = value else {
        return Ok(3000);
    };
    anyhow::ensure!(
        !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()),
        "PORT debe ser un entero entre 1 y 65535"
    );
    let port: u16 = value
        .parse()
        .map_err(|_| anyhow::anyhow!("PORT debe ser un entero entre 1 y 65535"))?;
    anyhow::ensure!(port != 0, "PORT debe ser un entero entre 1 y 65535");
    Ok(port)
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
            assert_eq!(error, "PORT debe ser un entero entre 1 y 65535");
        }
    }
}
