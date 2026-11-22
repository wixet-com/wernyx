use uuid::Uuid;

use super::super::domain::repository::{ProductFilters, ProductSort};
use super::super::domain::{
    model::{NewProduct, Product},
    repository::{ProductListQuery, ProductRepository},
};
use wx_api::{
    application::ApplicationError,
    pagination::{CursorPage, CursorSigner, SortDirection},
};

#[derive(Debug, Clone)]
pub struct ListProductsInput {
    pub limit: u16,
    pub sort: ProductSort,
    pub direction: SortDirection,
    pub name: Option<String>,
    pub after: Option<String>,
}

/// Application entrypoints for product operations; repository access is private.
#[derive(Clone)]
pub struct UseCases<R> {
    repository: R,
    signer: CursorSigner,
}

impl<R: ProductRepository> UseCases<R> {
    pub fn new(repository: R, signer: CursorSigner) -> Self {
        Self { repository, signer }
    }

    pub async fn create_product(
        &self,
        owner_id: Uuid,
        product: NewProduct,
    ) -> Result<Product, ApplicationError> {
        Ok(self.repository.create(owner_id, &product).await?)
    }

    pub async fn list_products(
        &self,
        owner_id: Uuid,
        input: ListProductsInput,
    ) -> Result<CursorPage<Product>, ApplicationError> {
        let query = ProductListQuery::new(
            input.limit,
            input.sort,
            input.direction,
            ProductFilters {
                user_id: owner_id,
                name: input.name,
            },
            input.after.as_deref(),
            &self.signer,
        )?;
        let rows = self.repository.list(&query).await?;
        Ok(query.into_page(rows, &self.signer)?)
    }

    pub async fn list_user_products(
        &self,
        authenticated_user: Uuid,
        parent_id: Uuid,
        input: ListProductsInput,
    ) -> Result<CursorPage<Product>, ApplicationError> {
        if authenticated_user != parent_id {
            return Err(ApplicationError::NotFound);
        }
        self.list_products(authenticated_user, input).await
    }

    pub async fn delete_product(&self, owner_id: Uuid, id: Uuid) -> Result<(), ApplicationError> {
        if self.repository.delete(owner_id, id).await? {
            Ok(())
        } else {
            Err(ApplicationError::NotFound)
        }
    }
}
