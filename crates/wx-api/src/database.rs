use deadpool_postgres::{Manager, Pool};
use rustls::{ClientConfig, RootCertStore, crypto::ring::default_provider};
use std::sync::Arc;
use tokio_postgres::{Config, NoTls, config::SslMode};
use tokio_postgres_rustls::MakeRustlsConnect;
use url::Url;

mod transaction;
pub use transaction::{Isolation, MAX_TRANSACTION_ATTEMPTS, TransactionFuture, transaction};

/// Patrón `ILIKE` para un filtro «contiene» literal: `%`, `_` y `\` del valor dejan de
/// ser comodines. `None` devuelve `%`, que coincide con todo (filtro ausente).
///
/// El valor ya llega normalizado y validado desde la frontera HTTP; ver la plantilla de
/// búsqueda híbrida en `guides::pagination`.
pub fn contains_pattern(value: Option<&str>) -> String {
    let Some(value) = value else {
        return "%".to_owned();
    };
    let mut pattern = String::with_capacity(value.len() + 2);
    pattern.push('%');
    for character in value.chars() {
        if matches!(character, '%' | '_' | '\\') {
            pattern.push('\\');
        }
        pattern.push(character);
    }
    pattern.push('%');
    pattern
}

/// Nombre de la restricción violada (`UNIQUE`, `FOREIGN KEY`, `CHECK` o `EXCLUDE`) por una
/// sentencia, para traducirla en el adaptador a un resultado del dominio. Una FK
/// `ON DELETE RESTRICT` informa `restrict_violation` (23001) y `NO ACTION`,
/// `foreign_key_violation` (23503): ambas se reconocen.
///
/// Comparar siempre con el nombre declarado explícitamente en el esquema, no con el código
/// SQLSTATE solo: otra restricción de la misma clase es un error distinto. Para un error ya
/// convertido a `anyhow`, usar `error.downcast_ref::<tokio_postgres::Error>()`.
///
/// ```rust,ignore
/// match delete_user_by_id().bind(&client, &id).await {
///     Ok(0) => Ok(UserDeletion::NotFound),
///     Ok(_) => Ok(UserDeletion::Deleted),
///     Err(error) if violated_constraint(&error) == Some("products_user_id_fkey") => {
///         Ok(UserDeletion::HasProducts)
///     }
///     Err(error) => Err(error.into()),
/// }
/// ```
pub fn violated_constraint(error: &tokio_postgres::Error) -> Option<&str> {
    use tokio_postgres::error::SqlState;

    let error = error.as_db_error()?;
    let code = error.code();
    let integrity = *code == SqlState::UNIQUE_VIOLATION
        || *code == SqlState::FOREIGN_KEY_VIOLATION
        || *code == SqlState::RESTRICT_VIOLATION
        || *code == SqlState::CHECK_VIOLATION
        || *code == SqlState::EXCLUSION_VIOLATION;
    if integrity { error.constraint() } else { None }
}

pub fn create_pool(database_url: &str) -> anyhow::Result<Pool> {
    let config = parse_database_url(database_url)?;
    let manager = if config.get_ssl_mode() == SslMode::Disable {
        Manager::new(config, NoTls)
    } else {
        Manager::new(config, rustls_connector()?)
    };

    Ok(Pool::builder(manager).max_size(20).build()?)
}

fn parse_database_url(database_url: &str) -> anyhow::Result<Config> {
    let url = Url::parse(database_url).map_err(|_| anyhow::anyhow!("invalid DATABASE_URL"))?;
    if url.scheme() != "postgres" && url.scheme() != "postgresql" {
        anyhow::bail!("DATABASE_URL must use postgres or postgresql scheme");
    }

    let sslmodes = url
        .query_pairs()
        .filter(|(key, _)| key.eq_ignore_ascii_case("sslmode"))
        .map(|(_, value)| value.into_owned())
        .collect::<Vec<_>>();
    if sslmodes.len() > 1 {
        anyhow::bail!("DATABASE_URL must not contain duplicate sslmode parameters");
    }

    let mut config: Config = database_url
        .parse()
        .map_err(|_| anyhow::anyhow!("invalid DATABASE_URL"))?;
    let ssl_mode = match sslmodes.first().map(String::as_str) {
        None | Some("disable") => SslMode::Disable,
        Some("require") => SslMode::Require,
        Some("prefer") => anyhow::bail!("DATABASE_URL sslmode=prefer is not supported"),
        Some(_) => anyhow::bail!("DATABASE_URL has an unsupported sslmode"),
    };
    config.ssl_mode(ssl_mode);
    Ok(config)
}

fn rustls_connector() -> anyhow::Result<MakeRustlsConnect> {
    // Selecting the provider explicitly avoids relying on global provider
    // installation when optional features (such as reqwest) are enabled.
    let provider = Arc::new(default_provider());
    let roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| anyhow::anyhow!("unable to configure PostgreSQL TLS"))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(MakeRustlsConnect::new(config))
}

pub async fn check_connection(pool: &Pool) -> anyhow::Result<()> {
    let client = pool.get().await?;
    client.simple_query("SELECT 1").await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contains_pattern_escapes_like_wildcards() {
        assert_eq!(contains_pattern(None), "%");
        assert_eq!(contains_pattern(Some("Ana")), "%Ana%");
        assert_eq!(contains_pattern(Some("50%_a\\b")), r"%50\%\_a\\b%");
    }

    fn ssl_mode(url: &str) -> anyhow::Result<SslMode> {
        Ok(parse_database_url(url)?.get_ssl_mode())
    }

    #[test]
    fn defaults_to_disabling_tls_and_accepts_explicit_disable() {
        for url in [
            "postgres://user:secret@localhost/db",
            "postgresql://user:secret@localhost/db?sslmode=disable",
            "postgres://user:secret@localhost/db?application_name=api&sslmode=disable",
        ] {
            assert_eq!(ssl_mode(url).unwrap(), SslMode::Disable);
        }
    }

    #[test]
    fn requires_tls_for_explicit_require_including_percent_encoded_query() {
        for url in [
            "postgres://user:secret@localhost/db?sslmode=require",
            "postgres://user:secret@localhost/db?%73slmode=require",
        ] {
            assert_eq!(ssl_mode(url).unwrap(), SslMode::Require);
        }
    }

    #[test]
    fn rejects_prefer_unknown_modes_duplicates_and_invalid_urls_without_secrets() {
        for url in [
            "postgres://user:topsecret@localhost/db?sslmode=prefer",
            "postgres://user:topsecret@localhost/db?sslmode=verify-ca",
            "postgres://user:topsecret@localhost/db?sslmode=",
            "postgres://user:topsecret@localhost/db?sslmode=disable&sslmode=require",
            "not a postgres URL with topsecret",
            "https://user:topsecret@localhost/db",
        ] {
            let error = parse_database_url(url).unwrap_err().to_string();
            assert!(!error.contains("topsecret"), "secret leaked in: {error}");
            assert!(!error.contains("user"), "URL content leaked in: {error}");
        }
    }

    #[test]
    fn constructs_rustls_connector_with_explicit_provider() {
        rustls_connector().expect("TLS connector should not rely on a global provider");
    }

    #[tokio::test]
    #[ignore = "Requiere TEST_DATABASE_URL; solo comprueba conexión y transporte mediante SELECT"]
    async fn postgres_bootstrap_connection() -> anyhow::Result<()> {
        let url = std::env::var("TEST_DATABASE_URL")?;
        let pool = create_pool(&url)?;
        check_connection(&pool).await?;
        // In require mode, successful connection necessarily passed the TLS
        // handshake and certificate verification. pg_stat_ssl cannot prove
        // client-to-proxy transport when a managed endpoint terminates TLS.
        pool.close();
        Ok(())
    }

    #[tokio::test]
    async fn require_mode_does_not_fall_back_when_server_refuses_tls() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut ssl_request = [0; 8];
            socket.read_exact(&mut ssl_request).await.unwrap();
            assert_eq!(&ssl_request[4..], &[4, 210, 22, 47]);
            socket.write_all(b"N").await.unwrap();
        });

        let url = format!("postgres://user:secret@{address}/db?sslmode=require");
        let error = match tokio_postgres::connect(&url, rustls_connector().unwrap()).await {
            Ok(_) => panic!("require must fail instead of retrying in plaintext"),
            Err(error) => error,
        };
        assert!(!error.to_string().contains("secret"));
        server.await.unwrap();
    }
}
