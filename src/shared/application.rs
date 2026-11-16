//! Transport-independent errors returned by application use cases.

use std::fmt;

#[derive(Debug)]
pub enum ApplicationError {
    NotFound,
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
            Self::InvalidCursor => formatter.write_str("invalid pagination cursor"),
            Self::Internal(error) => write!(formatter, "application operation failed: {error}"),
        }
    }
}

impl std::error::Error for ApplicationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Internal(error) => Some(error.as_ref()),
            Self::NotFound | Self::InvalidCursor => None,
        }
    }
}

impl From<crate::shared::pagination::PaginationError> for ApplicationError {
    fn from(error: crate::shared::pagination::PaginationError) -> Self {
        match error {
            crate::shared::pagination::PaginationError::InvalidCursor => Self::InvalidCursor,
            crate::shared::pagination::PaginationError::Internal(error) => Self::Internal(error),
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
