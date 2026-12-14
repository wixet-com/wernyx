use deadpool_postgres::{Manager, Pool};
use rustls::{ClientConfig, RootCertStore, crypto::aws_lc_rs::default_provider};
use std::{fmt, ops::RangeInclusive, sync::Arc, time::Duration};
use tokio_postgres::{Config, NoTls, config::SslMode};
use tokio_postgres_rustls::MakeRustlsConnect;
use url::Url;

mod transaction;
pub use transaction::{
    Isolation, MAX_TRANSACTION_ATTEMPTS, TransactionError, TransactionFuture, transaction,
};

use crate::error::{ConfigError, ensure_config};

/// `ILIKE` pattern for a literal "contains" filter: the value's `%`, `_` and `\` stop being
/// wildcards. `None` returns `%`, which matches everything (absent filter).
///
/// The value arrives already normalized and validated from the HTTP boundary; see the hybrid
/// search template in `guides::pagination`.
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

/// Name of the constraint (`UNIQUE`, `FOREIGN KEY`, `CHECK` or `EXCLUDE`) violated by a
/// statement, to translate it into a domain result in the adapter. An FK
/// `ON DELETE RESTRICT` reports `restrict_violation` (23001) and `NO ACTION` reports
/// `foreign_key_violation` (23503): both are recognized.
///
/// Always compare against the name explicitly declared in the schema, not the SQLSTATE code
/// alone: another constraint of the same class is a different error. For an error already
/// converted to `anyhow`, use `error.downcast_ref::<tokio_postgres::Error>()`.
///
/// To find out whether the row being deleted is still referenced by tables of **other**
/// modules, whose names the adapter must not know, use [`is_referenced`].
///
/// ```rust,ignore
/// match insert_user().bind(&client, &user.email).await {
///     Ok(_) => Ok(UserCreation::Created),
///     Err(error) if violated_constraint(&error) == Some("users_email_key") => {
///         Ok(UserCreation::EmailTaken)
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

/// `true` if the statement failed because the row it deletes (or whose key it changes) is
/// still referenced by an `ON DELETE RESTRICT` (23001) or `NO ACTION` (23503) FK.
///
/// This is how to translate "has associated data" when the referencing tables belong to
/// other modules: the parent module's adapter does not know their names or constraints (see
/// "Between modules" in [`guides::application_structure`](crate::guides::application_structure)).
/// Use it only on a `DELETE` (or key `UPDATE`) of the parent table, where that class of
/// error has no other possible cause. For your own constraints, compare the name with
/// [`violated_constraint`].
///
/// ```rust,ignore
/// match delete_user_by_id().bind(&client, &id).await {
///     Ok(0) => Ok(UserDeletion::NotFound),
///     Ok(_) => Ok(UserDeletion::Deleted),
///     Err(error) if is_referenced(&error) => Ok(UserDeletion::InUse),
///     Err(error) => Err(error.into()),
/// }
/// ```
pub fn is_referenced(error: &tokio_postgres::Error) -> bool {
    use tokio_postgres::error::SqlState;

    error.code().is_some_and(|code| {
        *code == SqlState::RESTRICT_VIOLATION || *code == SqlState::FOREIGN_KEY_VIOLATION
    })
}

/// Default pool connections for the HTTP server.
pub const DEFAULT_MAX_CONNECTIONS: usize = 20;
/// Default pool connections for the Lambda runtime: each instance handles one invocation
/// at a time, and the second leaves room for a concurrent query within the same handler.
pub const DEFAULT_LAMBDA_MAX_CONNECTIONS: usize = 2;
/// Default maximum wait for a free connection.
pub const DEFAULT_POOL_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_CONNECTIONS: RangeInclusive<usize> = 1..=500;
const POOL_TIMEOUT_SECONDS: RangeInclusive<u64> = 1..=60;

/// PostgreSQL pool configuration, to declare from code with
/// [`Components::database_with`](crate::Components::database_with), for example with a URL
/// obtained from a secrets manager.
///
/// Values not set take the library defaults, never environment variables:
/// [`DEFAULT_MAX_CONNECTIONS`] (or [`DEFAULT_LAMBDA_MAX_CONNECTIONS`] on Lambda) and
/// [`DEFAULT_POOL_TIMEOUT`]. It is validated at startup, with the same rules as `DATABASE_URL`,
/// `DATABASE_POOL_MAX_SIZE` and `DATABASE_POOL_TIMEOUT_SECONDS`. `Debug` does not show the URL.
///
/// ```
/// use std::time::Duration;
/// use wx_api::database::DatabaseConfig;
///
/// let config = DatabaseConfig::new("postgres://api@db.internal/app?sslmode=require")
///     .max_connections(5)
///     .pool_timeout(Duration::from_secs(2));
/// ```
#[derive(Clone)]
pub struct DatabaseConfig {
    url: String,
    max_connections: Option<usize>,
    pool_timeout: Option<Duration>,
}

impl fmt::Debug for DatabaseConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DatabaseConfig")
            .field("url", &"[REDACTED]")
            .field("max_connections", &self.max_connections)
            .field("pool_timeout", &self.pool_timeout)
            .finish()
    }
}

impl DatabaseConfig {
    /// `postgres://` or `postgresql://` URL; TLS per `sslmode`, like `DATABASE_URL`.
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            max_connections: None,
            pool_timeout: None,
        }
    }

    /// Maximum pool connections (1–500).
    pub fn max_connections(mut self, connections: usize) -> Self {
        self.max_connections = Some(connections);
        self
    }

    /// Maximum wait for a free connection before failing (1–60 s, in whole seconds).
    pub fn pool_timeout(mut self, timeout: Duration) -> Self {
        self.pool_timeout = Some(timeout);
        self
    }

    /// `DATABASE_URL`, `DATABASE_POOL_MAX_SIZE` y `DATABASE_POOL_TIMEOUT_SECONDS`.
    pub(crate) fn from_env() -> Result<Self, ConfigError> {
        Self::from_values(
            crate::configuration::required("DATABASE_URL")?,
            crate::configuration::optional("DATABASE_POOL_MAX_SIZE")?.as_deref(),
            crate::configuration::optional("DATABASE_POOL_TIMEOUT_SECONDS")?.as_deref(),
        )
    }

    fn from_values(
        url: String,
        max_connections: Option<&str>,
        pool_timeout: Option<&str>,
    ) -> Result<Self, ConfigError> {
        let mut config = Self::new(url);
        if let Some(value) = max_connections {
            let connections = crate::configuration::parse_integer(
                "DATABASE_POOL_MAX_SIZE",
                value,
                *MAX_CONNECTIONS.start() as u64..=*MAX_CONNECTIONS.end() as u64,
                "connections",
            )?;
            config.max_connections = Some(connections as usize);
        }
        if let Some(value) = pool_timeout {
            let seconds = crate::configuration::parse_integer(
                "DATABASE_POOL_TIMEOUT_SECONDS",
                value,
                POOL_TIMEOUT_SECONDS,
                "seconds",
            )?;
            config.pool_timeout = Some(Duration::from_secs(seconds));
        }
        Ok(config)
    }

    /// Validates the configuration and creates the pool without connecting.
    pub(crate) fn create_pool(&self, lambda: bool) -> Result<Pool, ConfigError> {
        let max_connections = self.max_connections.unwrap_or(if lambda {
            DEFAULT_LAMBDA_MAX_CONNECTIONS
        } else {
            DEFAULT_MAX_CONNECTIONS
        });
        ensure_config!(
            MAX_CONNECTIONS.contains(&max_connections),
            "DATABASE_POOL_MAX_SIZE",
            "Maximum pool connections out of range ({}–{})",
            MAX_CONNECTIONS.start(),
            MAX_CONNECTIONS.end()
        );
        let pool_timeout = self.pool_timeout.unwrap_or(DEFAULT_POOL_TIMEOUT);
        ensure_config!(
            pool_timeout.subsec_nanos() == 0
                && POOL_TIMEOUT_SECONDS.contains(&pool_timeout.as_secs()),
            "DATABASE_POOL_TIMEOUT_SECONDS",
            "Pool wait time out of range ({}–{} whole seconds)",
            POOL_TIMEOUT_SECONDS.start(),
            POOL_TIMEOUT_SECONDS.end()
        );
        build_pool(&self.url, max_connections, pool_timeout)
    }
}

/// Pool with the HTTP server defaults: [`DEFAULT_MAX_CONNECTIONS`] and
/// [`DEFAULT_POOL_TIMEOUT`]. For other values, see [`DatabaseConfig`].
pub fn create_pool(database_url: &str) -> Result<Pool, ConfigError> {
    build_pool(database_url, DEFAULT_MAX_CONNECTIONS, DEFAULT_POOL_TIMEOUT)
}

fn build_pool(
    database_url: &str,
    max_connections: usize,
    pool_timeout: Duration,
) -> Result<Pool, ConfigError> {
    let config = parse_database_url(database_url)?;
    let manager = if config.get_ssl_mode() == SslMode::Disable {
        Manager::new(config, NoTls)
    } else {
        Manager::new(config, rustls_connector()?)
    };

    // Without a maximum wait, a request with an exhausted pool would wait until the request
    // timeout. Creating and recycling connections has no limit of its own: `connect_timeout`
    // in the URL bounds it.
    Pool::builder(manager)
        .max_size(max_connections)
        .wait_timeout(Some(pool_timeout))
        .runtime(deadpool_postgres::Runtime::Tokio1)
        .build()
        .map_err(|_| ConfigError::new("Unable to create the PostgreSQL pool"))
}

fn parse_database_url(database_url: &str) -> Result<Config, ConfigError> {
    let invalid = |message: &'static str| ConfigError::of("DATABASE_URL", message);
    let url = Url::parse(database_url).map_err(|_| invalid("invalid DATABASE_URL"))?;
    if url.scheme() != "postgres" && url.scheme() != "postgresql" {
        return Err(invalid(
            "DATABASE_URL must use postgres or postgresql scheme",
        ));
    }

    let sslmodes = url
        .query_pairs()
        .filter(|(key, _)| key.eq_ignore_ascii_case("sslmode"))
        .map(|(_, value)| value.into_owned())
        .collect::<Vec<_>>();
    if sslmodes.len() > 1 {
        return Err(invalid(
            "DATABASE_URL must not contain duplicate sslmode parameters",
        ));
    }

    let mut config: Config = database_url
        .parse()
        .map_err(|_| invalid("invalid DATABASE_URL"))?;
    let ssl_mode = match sslmodes.first().map(String::as_str) {
        None | Some("disable") => SslMode::Disable,
        Some("require") => SslMode::Require,
        Some("prefer") => return Err(invalid("DATABASE_URL sslmode=prefer is not supported")),
        Some(_) => return Err(invalid("DATABASE_URL has an unsupported sslmode")),
    };
    config.ssl_mode(ssl_mode);
    Ok(config)
}

fn rustls_connector() -> Result<MakeRustlsConnect, ConfigError> {
    // Selecting the provider explicitly avoids relying on global provider
    // installation when optional features (such as reqwest) are enabled.
    let provider = Arc::new(default_provider());
    let roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| ConfigError::new("unable to configure PostgreSQL TLS"))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(MakeRustlsConnect::new(config))
}

/// Checks that PostgreSQL responds to `SELECT 1`.
///
/// [`Error::DatabaseUnavailable`](crate::Error::DatabaseUnavailable) if it does not respond
/// (see [`is_unavailable`]); [`Error::Configuration`](crate::Error::Configuration) if it
/// rejects the connection for another reason (credentials, missing database, TLS).
pub async fn check_connection(pool: &Pool) -> Result<(), crate::Error> {
    let result: anyhow::Result<()> = async {
        let client = pool.get().await?;
        client.simple_query("SELECT 1").await?;
        Ok(())
    }
    .await;
    result.map_err(|error| {
        if is_unavailable(&error) {
            crate::Error::DatabaseUnavailable(error)
        } else {
            crate::Error::Configuration(ConfigError::of(
                "DATABASE_URL",
                format!(
                    "PostgreSQL rejected the connection: {}",
                    crate::error::describe(&error)
                ),
            ))
        }
    })
}

/// Whether the error indicates that PostgreSQL is unavailable right now, rather than a failure
/// of the operation: pool exhausted or closed, connection impossible or lost, server shutting
/// down or out of free connections (`57P01`–`57P03`, `53300`). The HTTP boundary responds
/// `503 service_unavailable` instead of `500`.
///
/// It walks the cause chain, so it works with errors wrapped in `anyhow` or
/// [`crate::application::ApplicationError::Internal`].
pub fn is_unavailable(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        if let Some(error) = cause.downcast_ref::<deadpool_postgres::PoolError>() {
            return match error {
                deadpool_postgres::PoolError::Timeout(_) | deadpool_postgres::PoolError::Closed => {
                    true
                }
                deadpool_postgres::PoolError::Backend(error) => postgres_unavailable(error),
                _ => false,
            };
        }
        cause
            .downcast_ref::<tokio_postgres::Error>()
            .is_some_and(postgres_unavailable)
    })
}

fn postgres_unavailable(error: &tokio_postgres::Error) -> bool {
    use tokio_postgres::error::SqlState;

    match error.code() {
        Some(code) => {
            *code == SqlState::ADMIN_SHUTDOWN
                || *code == SqlState::CRASH_SHUTDOWN
                || *code == SqlState::CANNOT_CONNECT_NOW
                || *code == SqlState::TOO_MANY_CONNECTIONS
        }
        // No server response: connection refused, lost or unanswered. Authentication and TLS
        // errors also arrive without a code and are not transient. `tokio_postgres` does not
        // expose the error type: the `connect_timeout` timeout is only recognized by its text,
        // which is fixed.
        None => {
            error.is_closed()
                || error.to_string() == "timeout waiting for server"
                || std::error::Error::source(error)
                    .is_some_and(|source| source.downcast_ref::<std::io::Error>().is_some())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_database_is_recognized_through_wrappers() {
        use deadpool_postgres::{PoolError, TimeoutType};

        let timeout = || anyhow::Error::from(PoolError::Timeout(TimeoutType::Wait));
        assert!(is_unavailable(&timeout()));
        assert!(is_unavailable(&timeout().context("listing products")));
        assert!(is_unavailable(&anyhow::Error::from(PoolError::Closed)));
        // The adapter may return the `transaction` error with `?`, or the use case may wrap it
        // in `ApplicationError::Internal` before going back to `anyhow`.
        assert!(is_unavailable(&anyhow::Error::from(
            TransactionError::Failed(timeout())
        )));
        assert!(is_unavailable(&anyhow::Error::from(
            crate::application::ApplicationError::Internal(timeout())
        )));

        assert!(!is_unavailable(&anyhow::anyhow!("operation failure")));
        assert!(!is_unavailable(&anyhow::Error::from(
            TransactionError::Failed(anyhow::anyhow!("rule violated"))
        )));
    }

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

    const URL: &str = "postgres://user:topsecret@localhost/db";

    #[test]
    fn pool_defaults_depend_on_the_runtime() {
        let config = DatabaseConfig::new(URL);
        let http = config.create_pool(false).unwrap();
        assert_eq!(http.status().max_size, DEFAULT_MAX_CONNECTIONS);
        assert_eq!(http.timeouts().wait, Some(DEFAULT_POOL_TIMEOUT));
        let lambda = config.create_pool(true).unwrap();
        assert_eq!(lambda.status().max_size, DEFAULT_LAMBDA_MAX_CONNECTIONS);
        assert_eq!(
            create_pool(URL).unwrap().status().max_size,
            DEFAULT_MAX_CONNECTIONS
        );
    }

    #[test]
    fn explicit_pool_values_apply_in_every_runtime() {
        let config = DatabaseConfig::new(URL)
            .max_connections(7)
            .pool_timeout(Duration::from_secs(3));
        for lambda in [false, true] {
            let pool = config.create_pool(lambda).unwrap();
            assert_eq!(pool.status().max_size, 7);
            assert_eq!(pool.timeouts().wait, Some(Duration::from_secs(3)));
        }
    }

    #[test]
    fn pool_values_from_the_environment_are_validated_without_echoing_them() {
        let config = DatabaseConfig::from_values(URL.into(), Some("500"), Some("60")).unwrap();
        let pool = config.create_pool(true).unwrap();
        assert_eq!(pool.status().max_size, 500);
        assert_eq!(pool.timeouts().wait, Some(Duration::from_secs(60)));

        for (size, timeout) in [
            (Some("0"), None),
            (Some("501"), None),
            (Some("+5"), None),
            (Some("five"), None),
            (None, Some("0")),
            (None, Some("61")),
            (None, Some("1.5")),
        ] {
            let error = DatabaseConfig::from_values(URL.into(), size, timeout)
                .unwrap_err()
                .to_string();
            for value in size.into_iter().chain(timeout) {
                assert!(!error.contains(&format!(": {value}")), "{error}");
            }
            assert!(error.contains("DATABASE_POOL_"), "{error}");
        }
    }

    #[test]
    fn explicit_pool_values_out_of_range_fail_at_startup() {
        for config in [
            DatabaseConfig::new(URL).max_connections(0),
            DatabaseConfig::new(URL).max_connections(501),
            DatabaseConfig::new(URL).pool_timeout(Duration::ZERO),
            DatabaseConfig::new(URL).pool_timeout(Duration::from_millis(1500)),
            DatabaseConfig::new(URL).pool_timeout(Duration::from_secs(61)),
        ] {
            assert!(config.create_pool(false).is_err(), "{config:?}");
        }
    }

    #[test]
    fn database_config_debug_hides_the_url() {
        let debug = format!("{:?}", DatabaseConfig::new(URL).max_connections(3));
        assert!(
            !debug.contains("topsecret") && !debug.contains("localhost"),
            "{debug}"
        );
        assert!(debug.contains("max_connections: Some(3)"), "{debug}");
    }

    #[tokio::test]
    #[ignore = "Requires TEST_DATABASE_URL"]
    async fn postgres_pool_exhaustion_fails_after_the_pool_timeout() -> anyhow::Result<()> {
        let url = std::env::var("TEST_DATABASE_URL")?;
        let pool = DatabaseConfig::new(url)
            .max_connections(1)
            .pool_timeout(Duration::from_secs(1))
            .create_pool(false)?;
        let _held = pool.get().await?;
        let started = std::time::Instant::now();
        let error = pool.get().await.expect_err("the pool is exhausted");
        assert!(
            matches!(error, deadpool_postgres::PoolError::Timeout(_)),
            "{error}"
        );
        assert!(started.elapsed() < Duration::from_secs(3));
        assert!(
            is_unavailable(&anyhow::Error::from(error)),
            "HTTP must respond 503"
        );
        Ok(())
    }

    #[tokio::test]
    async fn unreachable_server_is_unavailable_not_a_configuration_error() {
        // Port 1 on loopback: connection refused without depending on the network.
        let pool = DatabaseConfig::new("postgres://api@127.0.0.1:1/app")
            .pool_timeout(Duration::from_secs(2))
            .create_pool(false)
            .unwrap();
        let error = check_connection(&pool).await.unwrap_err();
        assert!(
            matches!(error, crate::Error::DatabaseUnavailable(_)),
            "{error:?}"
        );
    }

    #[tokio::test]
    #[ignore = "Requires TEST_DATABASE_URL"]
    async fn postgres_referenced_rows_are_recognised_without_constraint_names() -> anyhow::Result<()>
    {
        let url = std::env::var("TEST_DATABASE_URL")?;
        let pool = create_pool(&url)?;
        let client = pool.get().await?;
        // Temporary tables: they disappear with the session and do not touch the schema.
        client
            .batch_execute(
                "CREATE TEMP TABLE parent (id int PRIMARY KEY);
                 CREATE TEMP TABLE restrict_child (parent_id int REFERENCES parent ON DELETE RESTRICT);
                 CREATE TEMP TABLE no_action_child (parent_id int REFERENCES parent);
                 CREATE TEMP TABLE unique_row (value int CONSTRAINT unique_row_value_key UNIQUE);
                 INSERT INTO parent VALUES (1), (2);
                 INSERT INTO restrict_child VALUES (1);
                 INSERT INTO no_action_child VALUES (2);
                 INSERT INTO unique_row VALUES (1);",
            )
            .await?;
        for id in [1, 2] {
            let error = client
                .execute("DELETE FROM parent WHERE id = $1", &[&id])
                .await
                .expect_err("the row is still referenced");
            assert!(is_referenced(&error), "{error}");
        }
        let duplicate = client
            .execute("INSERT INTO unique_row VALUES (1)", &[])
            .await
            .expect_err("duplicate value");
        assert!(!is_referenced(&duplicate));
        assert_eq!(
            violated_constraint(&duplicate),
            Some("unique_row_value_key")
        );
        drop(client);
        pool.close();
        Ok(())
    }

    #[tokio::test]
    #[ignore = "Requires TEST_DATABASE_URL; only checks connection and transport via SELECT"]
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
