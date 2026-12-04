//! Use case errors, independent of the transport.
//!
//! Pick the variant with the table in [`crate::guides::errors`].

use std::fmt;

#[derive(Debug)]
#[non_exhaustive]
pub enum ApplicationError {
    /// The resource does not exist or must not be revealed to this identity (e.g. it belongs
    /// to another owner). HTTP: `404 not_found`.
    NotFound,
    /// The identity may know the resource exists, but cannot perform the operation.
    /// HTTP: `403 forbidden`.
    Forbidden,
    /// The operation conflicts with the stored state: duplicate, dependents, a state that no
    /// longer allows it. `code` is stable and in `snake_case`; `message` is a fixed text for
    /// the client. Both are static so as not to leak data. HTTP: `409` with that `code`.
    Conflict {
        code: &'static str,
        message: &'static str,
    },
    InvalidCursor,
    Internal(anyhow::Error),
}

impl From<anyhow::Error> for ApplicationError {
    fn from(error: anyhow::Error) -> Self {
        Self::Internal(error)
    }
}

impl fmt::Display for ApplicationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => formatter.write_str("resource not found"),
            Self::Forbidden => formatter.write_str("operation not allowed"),
            Self::Conflict { code, .. } => write!(formatter, "conflict with current state: {code}"),
            Self::InvalidCursor => formatter.write_str("invalid pagination cursor"),
            Self::Internal(error) => write!(formatter, "application operation failed: {error}"),
        }
    }
}

impl std::error::Error for ApplicationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Internal(error) => Some(error.as_ref()),
            Self::NotFound | Self::Forbidden | Self::Conflict { .. } | Self::InvalidCursor => None,
        }
    }
}

impl From<crate::pagination::PaginationError> for ApplicationError {
    fn from(error: crate::pagination::PaginationError) -> Self {
        match error {
            crate::pagination::PaginationError::InvalidCursor => Self::InvalidCursor,
            crate::pagination::PaginationError::Internal(error) => Self::Internal(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ApplicationError;

    #[test]
    fn application_error_preserves_internal_error_as_source_and_converts_to_anyhow() {
        let error = ApplicationError::Internal(anyhow::anyhow!("repository failure"));
        assert!(error.to_string().contains("repository failure"));
        assert!(std::error::Error::source(&error).is_some());
        let anyhow_error: anyhow::Error = error.into();
        assert!(anyhow_error.to_string().contains("repository failure"));
    }
}
