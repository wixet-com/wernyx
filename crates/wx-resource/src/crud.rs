//! Use cases of a resource owned by the user, over one repository trait per operation.

use std::{fmt, future::Future};

use serde::{Serialize, de::DeserializeOwned};
use wx_api::{
    anyhow,
    application::ApplicationError,
    pagination::{CursorPage, CursorSigner, PageQuery, PageRequest, PaginationSpec},
    uuid::Uuid,
};

use crate::{Owner, Scoped};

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
    /// owner.
    fn delete(&self, owner: Owner, id: Uuid) -> impl Future<Output = anyhow::Result<bool>> + Send;
}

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
    /// already deleted.
    pub async fn delete(&self, owner: Owner, id: Uuid) -> Result<(), ApplicationError> {
        if self.repository.delete(owner, id).await? {
            Ok(())
        } else {
            Err(ApplicationError::NotFound)
        }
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
