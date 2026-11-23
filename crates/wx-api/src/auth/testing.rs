//! Servicios de autenticación para pruebas de routers (feature `test-util`, solo en
//! `[dev-dependencies]`).
//!
//! Sustituyen al provider real sin tocar los extractores: [`CurrentUser`](super::CurrentUser)
//! y [`OptionalUser`](super::OptionalUser) se comportan igual que en producción.
//!
//! ```
//! # #[derive(Clone)] struct User;
//! # impl wx_api::auth::AuthenticatedUser for User {
//! #     fn id(&self) -> uuid::Uuid { uuid::Uuid::nil() }
//! #     fn email(&self) -> &str { "" }
//! # }
//! use wx_api::auth::testing;
//!
//! let anonymous = testing::anonymous::<User>();   // CurrentUser → 401, OptionalUser → None
//! let ana = testing::authenticated(User);         // CurrentUser → User
//! ```

use axum::http::request::Parts;

use super::{AuthIdentity, AuthService, AuthenticatedUser, AuthenticationProvider, UserResolver};
use crate::http::ApiError;

/// Ninguna petición trae identidad.
pub fn anonymous<U: AuthenticatedUser>() -> AuthService<U> {
    AuthService::new(Fixed(None), Linked::<U>(None))
}

/// Todas las peticiones están autenticadas y vinculadas a `user`.
pub fn authenticated<U: AuthenticatedUser>(user: U) -> AuthService<U> {
    AuthService::new(Fixed(Some(identity())), Linked(Some(user)))
}

/// Todas las peticiones traen una identidad válida sin usuario local (`403` en
/// [`CurrentUser`](super::CurrentUser)).
pub fn unlinked<U: AuthenticatedUser>() -> AuthService<U> {
    AuthService::new(Fixed(Some(identity())), Linked::<U>(None))
}

fn identity() -> AuthIdentity {
    AuthIdentity {
        issuer: "https://issuer.test".into(),
        subject: "test-subject".into(),
        profile: None,
    }
}

struct Fixed(Option<AuthIdentity>);

impl AuthenticationProvider for Fixed {
    async fn authenticate(&self, _parts: &Parts) -> Result<Option<AuthIdentity>, ApiError> {
        Ok(self.0.clone())
    }
}

struct Linked<U>(Option<U>);

impl<U: AuthenticatedUser> UserResolver for Linked<U> {
    type User = U;

    async fn resolve(&self, _identity: &AuthIdentity) -> anyhow::Result<Option<U>> {
        Ok(self.0.clone())
    }
}
