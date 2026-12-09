//! Use cases of a singular resource: one item per user (a profile, settings), addressed by the
//! authenticated user alone, with no id.
//!
//! The repository implements the traits of the operations the resource has ([`Get`],
//! [`Create`], [`Update`], [`Delete`]) on the same [`Resource`] as a collection; [`Singular`]
//! gives each one its use case. The item belongs to the owner the repository receives, which
//! only the authenticated user builds ([`Owner::of`]), and no input names another one: there is
//! no other user's item to reach. Its table makes the owner unique (`user_id` as the primary key
//! or a `UNIQUE` column), so a second create cannot add another item.

use std::future::Future;

use wx_api::{
    anyhow,
    application::{ApplicationError, ConflictCode},
};

use crate::{Owner, crud::Resource};

/// Reads the owner's item.
pub trait Get: Resource {
    /// `None` when the owner has none.
    fn get(&self, owner: Owner) -> impl Future<Output = anyhow::Result<Option<Self::Item>>> + Send;
}

/// Creates the owner's item.
pub trait Create: Resource {
    /// The validated data of the item.
    type New: Send + Sync;

    /// `None` when the owner already has one; nothing changes then. Atomic in the SQL
    /// (`INSERT … ON CONFLICT (user_id) DO NOTHING RETURNING …`), so two concurrent creates make
    /// one item.
    fn create(
        &self,
        owner: Owner,
        new: &Self::New,
    ) -> impl Future<Output = anyhow::Result<Option<Self::Item>>> + Send;
}

/// Changes the owner's item.
pub trait Update: Resource {
    /// The validated changes; usually `Option` fields, where `None` keeps the value.
    type Changes: Send + Sync;

    /// The item after the change, or `None` when the owner has none.
    fn update(
        &self,
        owner: Owner,
        changes: &Self::Changes,
    ) -> impl Future<Output = anyhow::Result<Option<Self::Item>>> + Send;
}

/// Deletes the owner's item.
pub trait Delete: Resource {
    /// Whether an item was deleted: `false` when the owner has none.
    fn delete(&self, owner: Owner) -> impl Future<Output = anyhow::Result<bool>> + Send;
}

/// The owner already has the item a create would add. HTTP: `409 already_exists`.
pub struct AlreadyExists;

impl ConflictCode for AlreadyExists {
    const CODE: &'static str = "already_exists";
    const MESSAGE: &'static str = "The resource already exists";
}

/// The use cases of a singular resource: each operation the repository implements, with the
/// owner as the only key, `NotFound` when the owner has no item and [`AlreadyExists`] when a
/// create finds one.
///
/// It is the state of the generated operations of a `resource!` declared `singular`. Rules
/// beyond ownership go in the module's own use cases, which can hold a `Singular` and call it.
#[derive(Clone)]
pub struct Singular<R> {
    repository: R,
}

impl<R: Resource> Singular<R> {
    pub fn new(repository: R) -> Self {
        Self { repository }
    }

    /// The repository, for the module's own use cases.
    pub fn repository(&self) -> &R {
        &self.repository
    }
}

impl<R: Get> Singular<R> {
    /// `NotFound` when the owner has no item.
    pub async fn get(&self, owner: Owner) -> Result<R::Item, ApplicationError> {
        self.repository
            .get(owner)
            .await?
            .ok_or(ApplicationError::NotFound)
    }
}

impl<R: Create> Singular<R> {
    /// [`AlreadyExists`] when the owner already has an item.
    pub async fn create(&self, owner: Owner, new: R::New) -> Result<R::Item, ApplicationError> {
        self.repository
            .create(owner, &new)
            .await?
            .ok_or_else(|| AlreadyExists.into())
    }
}

impl<R: Update> Singular<R> {
    /// `NotFound` when the owner has no item.
    pub async fn update(
        &self,
        owner: Owner,
        changes: R::Changes,
    ) -> Result<R::Item, ApplicationError> {
        self.repository
            .update(owner, &changes)
            .await?
            .ok_or(ApplicationError::NotFound)
    }
}

impl<R: Delete> Singular<R> {
    /// `NotFound` when the owner has no item, also when it was already deleted.
    pub async fn delete(&self, owner: Owner) -> Result<(), ApplicationError> {
        if self.repository.delete(owner).await? {
            Ok(())
        } else {
            Err(ApplicationError::NotFound)
        }
    }
}
