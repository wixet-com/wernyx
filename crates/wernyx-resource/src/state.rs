//! The default state of a resource declared with [`resource!`](crate::resource).

use wernyx::{
    auth::{AuthService, AuthenticatedUser},
    axum::extract::FromRef,
};

use crate::{
    crud::{Crud, Resource},
    singular::Singular,
};

/// The state of a resource whose operations only need [`Crud`]: the generated ones, and custom
/// ones that take `Crud<R>`. It is what [`resource!`](crate::resource) uses when the declaration
/// has no `state`; a resource with custom operations that need more (the module's use cases)
/// declares its own state with `#[derive(Clone, wernyx::FromRef)]` and a `Crud<R>` field.
pub struct ResourceState<R, U: AuthenticatedUser> {
    crud: Crud<R>,
    auth: AuthService<U>,
}

impl<R: Resource, U: AuthenticatedUser> ResourceState<R, U> {
    /// `auth` authenticates the REST requests; the MCP tools take the user from the token.
    pub fn new(crud: Crud<R>, auth: AuthService<U>) -> Self {
        Self { crud, auth }
    }
}

impl<R: Clone, U: AuthenticatedUser> Clone for ResourceState<R, U> {
    fn clone(&self) -> Self {
        Self {
            crud: self.crud.clone(),
            auth: self.auth.clone(),
        }
    }
}

impl<R: Clone, U: AuthenticatedUser> FromRef<ResourceState<R, U>> for Crud<R> {
    fn from_ref(state: &ResourceState<R, U>) -> Self {
        state.crud.clone()
    }
}

impl<R, U: AuthenticatedUser> FromRef<ResourceState<R, U>> for AuthService<U> {
    fn from_ref(state: &ResourceState<R, U>) -> Self {
        state.auth.clone()
    }
}

/// The state of a singular resource whose operations only need [`Singular`]: what
/// [`resource!`](crate::resource) uses for a `singular` declaration without `state`. One with
/// custom operations that need more declares its own state with a `Singular<R>` field.
pub struct SingularState<R, U: AuthenticatedUser> {
    singular: Singular<R>,
    auth: AuthService<U>,
}

impl<R: Resource, U: AuthenticatedUser> SingularState<R, U> {
    /// `auth` authenticates the REST requests; the MCP tools take the user from the token.
    pub fn new(singular: Singular<R>, auth: AuthService<U>) -> Self {
        Self { singular, auth }
    }
}

impl<R: Clone, U: AuthenticatedUser> Clone for SingularState<R, U> {
    fn clone(&self) -> Self {
        Self {
            singular: self.singular.clone(),
            auth: self.auth.clone(),
        }
    }
}

impl<R: Clone, U: AuthenticatedUser> FromRef<SingularState<R, U>> for Singular<R> {
    fn from_ref(state: &SingularState<R, U>) -> Self {
        state.singular.clone()
    }
}

impl<R, U: AuthenticatedUser> FromRef<SingularState<R, U>> for AuthService<U> {
    fn from_ref(state: &SingularState<R, U>) -> Self {
        state.auth.clone()
    }
}
