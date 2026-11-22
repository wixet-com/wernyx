use std::future::Future;

use uuid::Uuid;

use super::model::{NewUser, User, UserRecord};

mod pagination;
pub use pagination::{UserFilters, UserListQuery, UserPosition, UserSort};

/// Resultado de borrar un usuario desde el CRUD público.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserDeletion {
    Deleted,
    NotFound,
    /// Tiene productos: la FK `ON DELETE RESTRICT` impide el borrado.
    HasProducts,
}

pub trait UserRepository: Clone + Send + Sync + 'static {
    fn find_by_id(&self, id: Uuid) -> impl Future<Output = anyhow::Result<Option<User>>> + Send;
    fn list(
        &self,
        query: &UserListQuery,
    ) -> impl Future<Output = anyhow::Result<Vec<UserRecord>>> + Send;
    fn create(&self, user: &NewUser) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn delete(&self, id: Uuid) -> impl Future<Output = anyhow::Result<UserDeletion>> + Send;
    /// Borra la cuenta y todos sus productos de forma atómica; `false` si no existía.
    fn delete_account(&self, id: Uuid) -> impl Future<Output = anyhow::Result<bool>> + Send;
}
