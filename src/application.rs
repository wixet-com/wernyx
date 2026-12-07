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
    /// Build it from a [`ConflictCode`], which the handler also documents.
    Conflict {
        code: &'static str,
        message: &'static str,
    },
    InvalidCursor,
    Internal(anyhow::Error),
}

/// One `409` case, declared once: the use case returns it and the handler documents it, so the
/// `code` a client receives is the one the OpenAPI document lists for that operation.
///
/// ```
/// use wx_api::application::{ApplicationError, ConflictCode};
///
/// /// The user still has data in other modules.
/// pub struct UserInUse;
///
/// impl ConflictCode for UserInUse {
///     const CODE: &'static str = "user_in_use";
///     const MESSAGE: &'static str = "The user has associated data and cannot be deleted";
/// }
///
/// fn delete(in_use: bool) -> Result<(), ApplicationError> {
///     if in_use {
///         return Err(UserInUse.into());
///     }
///     Ok(())
/// }
/// # assert!(matches!(delete(true), Err(ApplicationError::Conflict { code: "user_in_use", .. })));
/// ```
///
/// The handler lists it with [`Conflicts`](crate::http::Conflicts):
/// `responses((status = 204), Conflicts<UserInUse>)`. A module that returns another module's
/// conflict, as it is, documents that module's type.
pub trait ConflictCode {
    /// Stable, in `snake_case`: what clients compare.
    const CODE: &'static str;
    /// Fixed text, in English: the response's `message` and the OpenAPI description.
    const MESSAGE: &'static str;
}

impl<C: ConflictCode> From<C> for ApplicationError {
    fn from(_: C) -> Self {
        Self::Conflict {
            code: C::CODE,
            message: C::MESSAGE,
        }
    }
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
