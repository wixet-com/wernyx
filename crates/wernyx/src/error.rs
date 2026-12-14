//! Errors originated by `wernyx`.
//!
//! - [`Error`]: startup ([`crate::run`]) and constructors that access the network or the
//!   database. Its variants tell what to do: fix the configuration or retry.
//! - [`ConfigError`]: missing or invalid configuration, without the received value.
//!
//! Technical errors produced by the application (repositories, resolvers, `build_app`)
//! travel as [`anyhow::Error`]: the library does not know their types and only logs them or
//! translates them to `500`/`503`. See [`guides::errors`](crate::guides::errors).

use std::{borrow::Cow, error::Error as StdError, fmt};

/// Startup error of [`crate::run`] and of the library's constructors.
///
/// `Debug` shows the message, the cause chain (without PostgreSQL row data) and the
/// backtrace if captured (`RUST_LIB_BACKTRACE=1`), so `main` can return it as is.
#[derive(thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Missing or invalid configuration: fix it; retrying does not help.
    #[error(transparent)]
    Configuration(#[from] ConfigError),
    /// PostgreSQL did not respond when checking the connection. It may be temporary.
    #[error("PostgreSQL unavailable")]
    DatabaseUnavailable(#[source] anyhow::Error),
    /// The token issuer did not respond or its JWKS has no valid keys for the configuration.
    #[error("Authentication service unavailable")]
    AuthenticationUnavailable(#[source] anyhow::Error),
    /// The application's own startup error: returned by `build_app` or wrapped by `main`
    /// (`.map_err(wernyx::Error::Application)`, e.g. when reading secrets).
    #[error("The application failed to start")]
    Application(#[source] anyhow::Error),
    /// Runtime failure: opening the port, installing the signal handlers or the Lambda loop.
    #[error("The runtime failed")]
    Runtime(#[source] anyhow::Error),
}

impl Error {
    /// Classifies the error from `build_app`: if it comes from the library (for example, from
    /// `auth_service`), it keeps its variant.
    pub(crate) fn from_application(error: anyhow::Error) -> Self {
        match error.downcast::<Self>() {
            Ok(error) => error,
            Err(error) => match error.downcast::<ConfigError>() {
                Ok(error) => Self::Configuration(error),
                Err(error) => Self::Application(error),
            },
        }
    }

    fn inner(&self) -> Option<&anyhow::Error> {
        match self {
            Self::Configuration(_) => None,
            Self::DatabaseUnavailable(error)
            | Self::AuthenticationUnavailable(error)
            | Self::Application(error)
            | Self::Runtime(error) => Some(error),
        }
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self}")?;
        let mut cause = self.source();
        if cause.is_some() {
            write!(formatter, "\n\nCauses:")?;
        }
        while let Some(current) = cause {
            write!(formatter, "\n  - {}", describe_cause(current))?;
            cause = current.source();
        }
        if let Some(backtrace) = self.inner().map(anyhow::Error::backtrace)
            && backtrace.status() == std::backtrace::BacktraceStatus::Captured
        {
            write!(formatter, "\n\nBacktrace:\n{backtrace}")?;
        }
        Ok(())
    }
}

/// Missing or invalid configuration. The message never includes the received value.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
#[non_exhaustive]
pub struct ConfigError {
    setting: Option<&'static str>,
    message: Cow<'static, str>,
}

impl ConfigError {
    pub(crate) fn new(message: impl Into<Cow<'static, str>>) -> Self {
        Self {
            setting: None,
            message: message.into(),
        }
    }

    pub(crate) fn of(setting: &'static str, message: impl Into<Cow<'static, str>>) -> Self {
        Self {
            setting: Some(setting),
            message: message.into(),
        }
    }

    /// Affected environment variable (`DATABASE_URL`, `AUTH_ISSUER`…), also when the value
    /// was configured from code with its equivalent. `None` if it does not map to a single one.
    pub fn setting(&self) -> Option<&'static str> {
        self.setting
    }
}

/// Like `ensure!`, with a [`ConfigError`] tied to the `$setting` variable.
macro_rules! ensure_config {
    ($condition:expr, $setting:literal, $($message:tt)+) => {
        if !$condition {
            return Err($crate::error::ConfigError::of($setting, format!($($message)+)).into());
        }
    };
}
pub(crate) use ensure_config;

/// Cause chain of a technical error, like `{error:#}` but without row data: for
/// PostgreSQL errors, `DETAIL`, `HINT` and the context are omitted, since they may contain
/// values (`Key (email)=(ana@example.com) already exists`).
pub(crate) fn describe(error: &anyhow::Error) -> String {
    describe_chain(error.as_ref())
}

/// Like [`describe`], for any error (e.g. [`Error`]).
pub(crate) fn describe_chain(error: &(dyn StdError + 'static)) -> String {
    let mut parts = Vec::new();
    let mut cause = Some(error);
    while let Some(current) = cause {
        parts.push(describe_cause(current));
        cause = current.source();
    }
    parts.join(": ")
}

fn describe_cause(cause: &(dyn StdError + 'static)) -> String {
    match cause.downcast_ref::<tokio_postgres::error::DbError>() {
        Some(error) => describe_db_error(error),
        None => cause.to_string(),
    }
}

/// Severity, SQLSTATE and, if present, constraint, table and column. The message is omitted for
/// data errors (class `22`), whose text may include the rejected value.
fn describe_db_error(error: &tokio_postgres::error::DbError) -> String {
    let code = error.code().code();
    let mut text = if code.starts_with("22") {
        format!("{} SQLSTATE {code}", error.severity())
    } else {
        format!(
            "{}: {} (SQLSTATE {code})",
            error.severity(),
            error.message()
        )
    };
    for (name, value) in [
        ("constraint", error.constraint()),
        ("table", error.table()),
        ("column", error.column()),
    ] {
        if let Some(value) = value {
            text.push_str(&format!(" {name}={value}"));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_errors_keep_their_setting_through_anyhow() {
        // `build_app` can return a library ConfigError with `?`.
        let wrapped = anyhow::Error::from(ConfigError::of("DATABASE_URL", "missing"));
        let Error::Configuration(error) = Error::from_application(wrapped) else {
            panic!("should keep the configuration variant");
        };
        assert_eq!(error.setting(), Some("DATABASE_URL"));
        assert_eq!(error.to_string(), "missing");
    }

    #[test]
    fn build_app_errors_keep_library_variants() {
        let library =
            anyhow::Error::from(Error::AuthenticationUnavailable(anyhow::anyhow!("jwks")));
        assert!(matches!(
            Error::from_application(library),
            Error::AuthenticationUnavailable(_)
        ));
        let config = anyhow::Error::from(ConfigError::of("CURSOR_HMAC_KEY", "invalid"));
        assert!(matches!(
            Error::from_application(config),
            Error::Configuration(error) if error.setting() == Some("CURSOR_HMAC_KEY")
        ));
        assert!(matches!(
            Error::from_application(anyhow::anyhow!("own")),
            Error::Application(_)
        ));
    }

    #[test]
    fn debug_lists_causes_without_backtrace_by_default() {
        let error = Error::Application(anyhow::anyhow!("root").context("creating repository"));
        let debug = format!("{error:?}");
        assert!(
            debug.starts_with("The application failed to start\n\nCauses:"),
            "{debug}"
        );
        assert!(
            debug.contains("  - creating repository\n  - root"),
            "{debug}"
        );
    }
}
