//! Errores que origina `wx_api`.
//!
//! - [`Error`]: arranque ([`crate::run`]) y constructores que acceden a la red o la base de
//!   datos. Sus variantes distinguen qué hacer: corregir la configuración o reintentar.
//! - [`ConfigError`]: configuración ausente o inválida, sin el valor recibido.
//!
//! Los errores técnicos que la aplicación produce (repositorios, resolvers, `build_app`)
//! viajan como [`anyhow::Error`]: la biblioteca no conoce sus tipos y solo los registra o los
//! traduce a `500`/`503`. Ver [`guides::errors`](crate::guides::errors).

use std::{borrow::Cow, error::Error as StdError, fmt};

/// Error de arranque de [`crate::run`] y de los constructores de la biblioteca.
///
/// `Debug` muestra el mensaje, la cadena de causas (sin datos de filas de PostgreSQL) y el
/// backtrace si se capturó (`RUST_LIB_BACKTRACE=1`), para que `main` pueda devolverlo tal cual.
#[derive(thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Configuración ausente o inválida: corregirla; reintentar no sirve.
    #[error(transparent)]
    Configuration(#[from] ConfigError),
    /// PostgreSQL no respondió al comprobar la conexión. Puede ser temporal.
    #[error("PostgreSQL no está disponible")]
    DatabaseUnavailable(#[source] anyhow::Error),
    /// El emisor de tokens no respondió o su JWKS no tiene claves válidas para la configuración.
    #[error("El servicio de autenticación no está disponible")]
    AuthenticationUnavailable(#[source] anyhow::Error),
    /// Error propio de la aplicación al arrancar: lo devolvió `build_app` o el `main` lo
    /// envolvió (`.map_err(wx_api::Error::Application)`, p. ej. al leer secretos).
    #[error("La aplicación no pudo arrancar")]
    Application(#[source] anyhow::Error),
    /// Fallo del runtime: abrir el puerto, instalar las señales o el bucle de Lambda.
    #[error("El runtime falló")]
    Runtime(#[source] anyhow::Error),
}

impl Error {
    /// Clasifica el error de `build_app`: si viene de la biblioteca (por ejemplo, de
    /// `auth_service`), conserva su variante.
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
            write!(formatter, "\n\nCausas:")?;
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

/// Configuración ausente o inválida. El mensaje nunca incluye el valor recibido.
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

    /// Variable de entorno afectada (`DATABASE_URL`, `AUTH_ISSUER`…), también cuando el valor
    /// se configuró desde código con su equivalente. `None` si no corresponde a una sola.
    pub fn setting(&self) -> Option<&'static str> {
        self.setting
    }
}

/// Como `ensure!`, con un [`ConfigError`] asociado a la variable `$setting`.
macro_rules! ensure_config {
    ($condition:expr, $setting:literal, $($message:tt)+) => {
        if !$condition {
            return Err($crate::error::ConfigError::of($setting, format!($($message)+)).into());
        }
    };
}
pub(crate) use ensure_config;

/// Cadena de causas de un error técnico, como `{error:#}` pero sin datos de filas: de los
/// errores de PostgreSQL se omiten `DETAIL`, `HINT` y el contexto, que pueden contener
/// valores (`Key (email)=(ana@example.com) already exists`).
pub(crate) fn describe(error: &anyhow::Error) -> String {
    describe_chain(error.as_ref())
}

/// Como [`describe`], para cualquier error (p. ej. [`Error`]).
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

/// Severidad, SQLSTATE y, si los hay, restricción, tabla y columna. El mensaje se omite en los
/// errores de datos (clase `22`), cuyo texto puede incluir el valor rechazado.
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
        // `build_app` puede devolver con `?` un ConfigError de la biblioteca.
        let wrapped = anyhow::Error::from(ConfigError::of("DATABASE_URL", "falta"));
        let Error::Configuration(error) = Error::from_application(wrapped) else {
            panic!("debía conservar la variante de configuración");
        };
        assert_eq!(error.setting(), Some("DATABASE_URL"));
        assert_eq!(error.to_string(), "falta");
    }

    #[test]
    fn build_app_errors_keep_library_variants() {
        let library =
            anyhow::Error::from(Error::AuthenticationUnavailable(anyhow::anyhow!("jwks")));
        assert!(matches!(
            Error::from_application(library),
            Error::AuthenticationUnavailable(_)
        ));
        let config = anyhow::Error::from(ConfigError::of("CURSOR_HMAC_KEY", "inválida"));
        assert!(matches!(
            Error::from_application(config),
            Error::Configuration(error) if error.setting() == Some("CURSOR_HMAC_KEY")
        ));
        assert!(matches!(
            Error::from_application(anyhow::anyhow!("propio")),
            Error::Application(_)
        ));
    }

    #[test]
    fn debug_lists_causes_without_backtrace_by_default() {
        let error = Error::Application(anyhow::anyhow!("raíz").context("creando repositorio"));
        let debug = format!("{error:?}");
        assert!(
            debug.starts_with("La aplicación no pudo arrancar\n\nCausas:"),
            "{debug}"
        );
        assert!(
            debug.contains("  - creando repositorio\n  - raíz"),
            "{debug}"
        );
    }
}
