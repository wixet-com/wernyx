//! Use cases of a resource owned by the user, over one repository trait per operation.

use std::{fmt, future::Future};

use serde::{Serialize, de::DeserializeOwned};
use wernyx::{
    anyhow,
    application::{ApplicationError, ConflictCode},
    pagination::{CursorPage, CursorSigner, PageQuery, PageRequest, PaginationSpec},
    uuid::Uuid,
};

use crate::{Owner, Scoped, ScopedIn};

/// A resource owned by users: the repository's type of item.
///
/// Implement the operation traits the resource has ([`Create`], [`Get`], [`Update`],
/// [`Delete`], [`List`]) on its repository; [`Crud`] gives each one its use case. A missing
/// item and another owner's item are the same for every operation: the SQL scopes by owner and
/// reports nothing found.
pub trait Resource: Clone + Send + Sync + 'static {
    /// What the operations return (the domain model).
    type Item: Send;
}

/// Creates an item owned by `owner`.
pub trait Create: Resource {
    /// The validated data of a new item.
    type New: Send + Sync;

    fn create(
        &self,
        owner: Owner,
        new: &Self::New,
    ) -> impl Future<Output = anyhow::Result<Self::Item>> + Send;
}

/// Reads one of `owner`'s items.
pub trait Get: Resource {
    /// `None` when the item does not exist or belongs to another owner.
    fn get(
        &self,
        owner: Owner,
        id: Uuid,
    ) -> impl Future<Output = anyhow::Result<Option<Self::Item>>> + Send;
}

/// Changes one of `owner`'s items.
pub trait Update: Resource {
    /// The validated changes; usually `Option` fields, where `None` keeps the value.
    type Changes: Send + Sync;

    /// The item after the change, or `None` when it does not exist or belongs to another
    /// owner.
    fn update(
        &self,
        owner: Owner,
        id: Uuid,
        changes: &Self::Changes,
    ) -> impl Future<Output = anyhow::Result<Option<Self::Item>>> + Send;
}

/// Deletes one of `owner`'s items.
pub trait Delete: Resource {
    /// Whether an item was deleted: `false` when it does not exist or belongs to another
    /// owner. When other items still reference it (a parent with children, an `ON DELETE
    /// RESTRICT` foreign key), the error is [`InUse`]: `Err(InUse.into())`.
    fn delete(&self, owner: Owner, id: Uuid) -> impl Future<Output = anyhow::Result<bool>> + Send;
}

/// The item cannot be deleted because other items reference it. HTTP: `409 in_use`.
///
/// The repository returns it as its error when the delete breaks a reference
/// (`Err(error) if wernyx::database::is_referenced(&error) => Err(InUse.into())`), and
/// [`Crud::delete`] answers it as the conflict; `resource!`'s `delete(in_use)` documents it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InUse;

impl ConflictCode for InUse {
    const CODE: &'static str = "in_use";
    const MESSAGE: &'static str = "Other items depend on it; delete them first";
}

impl fmt::Display for InUse {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(Self::MESSAGE)
    }
}

impl std::error::Error for InUse {}

/// Creates an item of `owner` under one of their parents (`POST /products/{product_id}/variants`).
pub trait CreateIn: Resource {
    /// The validated data of a new item.
    type New: Send + Sync;

    /// `None` when the parent does not exist or belongs to another owner; nothing is created
    /// then. Atomic in the SQL (`INSERT … SELECT … WHERE EXISTS (the owner's parent)`), and the
    /// item's owner is the parent's (a composite foreign key `(parent_id, user_id)`).
    fn create_in(
        &self,
        owner: Owner,
        parent: Uuid,
        new: &Self::New,
    ) -> impl Future<Output = anyhow::Result<Option<Self::Item>>> + Send;
}

/// Lists a page of `owner`'s items under one of their parents.
pub trait ListIn: Resource {
    /// The listing's keyset specification; its filters are [`ScopedIn`] to the owner and the
    /// parent, so the cursor is bound to both.
    type Pagination: PaginationSpec<Row = Self::Item, Filters = ScopedIn<Self::Filters>>
        + Send
        + Sync;
    /// The client's filters, without the owner or the parent.
    type Filters: fmt::Debug + Clone + PartialEq + Serialize + DeserializeOwned + Send + Sync;

    /// Up to `query.fetch_limit()` items of `query.filters.parent()`, after `query.after` in
    /// the query's order, or `None` when the parent does not exist or belongs to another
    /// owner (`query.filters.owner()`).
    fn list_in(
        &self,
        query: &PageQuery<Self::Pagination>,
    ) -> impl Future<Output = anyhow::Result<Option<Vec<Self::Item>>>> + Send;
}

/// The sort field of a nested listing.
pub type SortInOf<R> = <<R as ListIn>::Pagination as PaginationSpec>::Sort;

/// Lists a page of `owner`'s items.
pub trait List: Resource {
    /// The listing's keyset specification; its filters are [`Scoped`] to the owner, so the
    /// cursor is bound to them.
    type Pagination: PaginationSpec<Row = Self::Item, Filters = Scoped<Self::Filters>> + Send + Sync;
    /// The client's filters, without the owner.
    type Filters: fmt::Debug + Clone + PartialEq + Serialize + DeserializeOwned + Send + Sync;

    /// Up to `query.fetch_limit()` rows of `query.filters.owner()`, after `query.after` in the
    /// query's order.
    fn list(
        &self,
        query: &PageQuery<Self::Pagination>,
    ) -> impl Future<Output = anyhow::Result<Vec<Self::Item>>> + Send;
}

/// The sort field of a listing.
pub type SortOf<R> = <<R as List>::Pagination as PaginationSpec>::Sort;

/// The use cases of an owned resource: each operation the repository implements, with the
/// owner as the scope and `NotFound` for what is missing or belongs to someone else.
///
/// It is the state of the module's generated operations, which call one method each. Rules
/// beyond ownership go in the module's own use cases, which can hold a `Crud` and call it.
#[derive(Clone)]
pub struct Crud<R> {
    repository: R,
    signer: CursorSigner,
}

impl<R: Resource> Crud<R> {
    /// `signer` signs the listing's cursors.
    pub fn new(repository: R, signer: CursorSigner) -> Self {
        Self { repository, signer }
    }

    /// The repository, for the module's own use cases.
    pub fn repository(&self) -> &R {
        &self.repository
    }
}

impl<R: Create> Crud<R> {
    pub async fn create(&self, owner: Owner, new: R::New) -> Result<R::Item, ApplicationError> {
        Ok(self.repository.create(owner, &new).await?)
    }
}

impl<R: Get> Crud<R> {
    /// `NotFound` when the item does not exist or belongs to another owner.
    pub async fn get(&self, owner: Owner, id: Uuid) -> Result<R::Item, ApplicationError> {
        self.repository
            .get(owner, id)
            .await?
            .ok_or(ApplicationError::NotFound)
    }
}

impl<R: Update> Crud<R> {
    /// `NotFound` when the item does not exist or belongs to another owner.
    pub async fn update(
        &self,
        owner: Owner,
        id: Uuid,
        changes: R::Changes,
    ) -> Result<R::Item, ApplicationError> {
        self.repository
            .update(owner, id, &changes)
            .await?
            .ok_or(ApplicationError::NotFound)
    }
}

impl<R: Delete> Crud<R> {
    /// `NotFound` when the item does not exist or belongs to another owner, also when it was
    /// already deleted; [`InUse`] (`409 in_use`) when other items reference it.
    pub async fn delete(&self, owner: Owner, id: Uuid) -> Result<(), ApplicationError> {
        match self.repository.delete(owner, id).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(ApplicationError::NotFound),
            Err(error) if error.is::<InUse>() => Err(InUse.into()),
            Err(error) => Err(error.into()),
        }
    }
}

impl<R: CreateIn> Crud<R> {
    /// `NotFound` when the parent does not exist or belongs to another owner.
    pub async fn create_in(
        &self,
        owner: Owner,
        parent: Uuid,
        new: R::New,
    ) -> Result<R::Item, ApplicationError> {
        self.repository
            .create_in(owner, parent, &new)
            .await?
            .ok_or(ApplicationError::NotFound)
    }
}

impl<R: ListIn> Crud<R> {
    /// One page of the owner's items under `parent`, or `NotFound` when the parent does not
    /// exist or belongs to another owner. The cursor is checked against the owner, the parent
    /// and the filters.
    pub async fn list_in(
        &self,
        owner: Owner,
        parent: Uuid,
        page: PageRequest<SortInOf<R>>,
        filters: R::Filters,
    ) -> Result<CursorPage<R::Item>, ApplicationError> {
        let query = PageQuery::<R::Pagination>::new(
            page,
            ScopedIn::new(owner, parent, filters),
            &self.signer,
        )?;
        let rows = self
            .repository
            .list_in(&query)
            .await?
            .ok_or(ApplicationError::NotFound)?;
        Ok(query.into_page(rows, &self.signer)?)
    }
}

impl<R: List> Crud<R> {
    /// One page of the owner's items. The cursor in `page` is checked against the owner and
    /// the filters: one issued to another owner, or with other filters or order, is rejected.
    pub async fn list(
        &self,
        owner: Owner,
        page: PageRequest<SortOf<R>>,
        filters: R::Filters,
    ) -> Result<CursorPage<R::Item>, ApplicationError> {
        let query =
            PageQuery::<R::Pagination>::new(page, Scoped::new(owner, filters), &self.signer)?;
        let rows = self.repository.list(&query).await?;
        Ok(query.into_page(rows, &self.signer)?)
    }
}
