use std::future::Future;

use uuid::Uuid;

use super::model::{NewProduct, Product};

mod pagination;
pub use pagination::{ProductFilters, ProductListQuery, ProductPosition, ProductSort};

pub trait ProductRepository: Clone + Send + Sync + 'static {
    fn create(
        &self,
        user_id: Uuid,
        product: &NewProduct,
    ) -> impl Future<Output = anyhow::Result<Product>> + Send;
    fn list(
        &self,
        query: &ProductListQuery,
    ) -> impl Future<Output = anyhow::Result<Vec<Product>>> + Send;
    fn delete(&self, user_id: Uuid, id: Uuid) -> impl Future<Output = anyhow::Result<bool>> + Send;
}
