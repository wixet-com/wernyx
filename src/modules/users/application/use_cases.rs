use uuid::Uuid;

use super::super::domain::repository::{UserDeletion, UserFilters, UserSort};
use super::super::domain::{
    model::{AppUser, NewUser, User, UserRecord},
    repository::{UserListQuery, UserRepository},
};
use wx_api::{
    application::ApplicationError,
    pagination::{CursorPage, CursorSigner, SortDirection},
};

#[derive(Debug, Clone)]
pub struct ListUsersInput {
    pub limit: u16,
    pub sort: UserSort,
    pub direction: SortDirection,
    pub filters: UserFilters,
    pub after: Option<String>,
}

/// Application entrypoints for user operations; handlers cannot access the repository.
#[derive(Clone)]
pub struct UseCases<R> {
    repository: R,
    signer: CursorSigner,
}

impl<R: UserRepository> UseCases<R> {
    pub fn new(repository: R, signer: CursorSigner) -> Self {
        Self { repository, signer }
    }

    pub async fn get_user(&self, id: Uuid) -> Result<User, ApplicationError> {
        self.repository
            .find_by_id(id)
            .await?
            .ok_or(ApplicationError::NotFound)
    }

    pub async fn list_users(
        &self,
        input: ListUsersInput,
    ) -> Result<CursorPage<UserRecord>, ApplicationError> {
        let query = UserListQuery::new(
            input.limit,
            input.sort,
            input.direction,
            input.filters,
            input.after.as_deref(),
            &self.signer,
        )?;
        let rows = self.repository.list(&query).await?;
        Ok(query.into_page(rows, &self.signer)?)
    }

    pub async fn create_user(&self, user: NewUser) -> Result<(), ApplicationError> {
        self.repository.create(&user).await?;
        Ok(())
    }

    /// El CRUD público no borra productos en cascada: un usuario con productos es un
    /// conflicto con el estado guardado. La baja completa es `delete_account`.
    pub async fn delete_user(&self, id: Uuid) -> Result<(), ApplicationError> {
        match self.repository.delete(id).await? {
            UserDeletion::Deleted => Ok(()),
            UserDeletion::NotFound => Err(ApplicationError::NotFound),
            UserDeletion::HasProducts => Err(ApplicationError::Conflict {
                code: "user_has_products",
                message: "El usuario tiene productos y no puede eliminarse",
            }),
        }
    }

    /// Baja de la cuenta autenticada y de sus productos. `user_id` es el UUID local
    /// hidratado, nunca un valor enviado por el cliente. Borrar la fila local no revoca
    /// la identidad externa: un acceso posterior con perfil suficiente la recrea.
    pub async fn delete_account(&self, user_id: Uuid) -> Result<(), ApplicationError> {
        if self.repository.delete_account(user_id).await? {
            Ok(())
        } else {
            // Una baja concurrente ya la eliminó tras la hidratación.
            Err(ApplicationError::NotFound)
        }
    }

    pub fn me(&self, user: AppUser) -> AppUser {
        user
    }
}
