use database::queries::users::{
    self, delete_account, delete_user_by_id, get_user_by_id, insert_user,
};
use deadpool_postgres::Pool;
use uuid::Uuid;

use super::super::domain::model::{AppUser, NewUser, User, UserRecord};
use super::super::domain::repository::{
    UserDeletion, UserListQuery, UserPosition, UserRepository, UserSort,
};
use super::UserMetrics;
use wx_api::auth::{AuthIdentity, UserResolver};
use wx_api::database::{contains_pattern, violated_constraint};
use wx_api::pagination::{SEARCH_SCAN_BUDGET, SortDirection};

#[derive(Clone)]
pub struct PostgresUserRepository {
    pool: Pool,
    metrics: UserMetrics,
}

impl PostgresUserRepository {
    pub fn new(pool: Pool, metrics: UserMetrics) -> Self {
        Self { pool, metrics }
    }
}

impl UserResolver for PostgresUserRepository {
    type User = AppUser;

    async fn resolve(&self, identity: &AuthIdentity) -> anyhow::Result<Option<AppUser>> {
        let client = self.pool.get().await?;
        let user = users::get_user_by_identity()
            .bind(&client, &identity.issuer, &identity.subject)
            .map(|user| AppUser {
                id: user.id,
                email: user.email.into(),
                first_name: user.first_name.into(),
                last_name: user.last_name.into(),
            })
            .opt()
            .await?;
        if user.is_some() {
            return Ok(user);
        }
        let Some(profile) = &identity.profile else {
            return Ok(None);
        };
        // El perfil ya fue normalizado y validado por el adaptador de entrada.
        // El UUIDv7 lo genera PostgreSQL; email no se usa para vincular cuentas.
        let (user, inserted) = users::provision_user_by_identity()
            .bind(
                &client,
                &profile.name,
                &profile.email,
                &identity.issuer,
                &identity.subject,
            )
            .map(|user| {
                let account = AppUser {
                    id: user.id,
                    email: user.email.into(),
                    first_name: user.first_name.into(),
                    last_name: user.last_name.into(),
                };
                (account, user.inserted)
            })
            .one()
            .await?;
        // Solo cuenta la sentencia que creó la fila: en un alta concurrente, las demás
        // reciben la cuenta ganadora con `inserted = false`.
        if inserted {
            self.metrics.provisioned();
        }
        Ok(Some(user))
    }
}

impl UserRepository for PostgresUserRepository {
    async fn delete(&self, id: Uuid) -> anyhow::Result<UserDeletion> {
        let client = self.pool.get().await?;
        // La FK decide en la misma sentencia: sin comprobar antes, no hay carrera con un
        // producto creado entre la comprobación y el borrado.
        match delete_user_by_id().bind(&client, &id).await {
            Ok(0) => Ok(UserDeletion::NotFound),
            Ok(_) => Ok(UserDeletion::Deleted),
            Err(error) if violated_constraint(&error) == Some("products_user_id_fkey") => {
                Ok(UserDeletion::HasProducts)
            }
            Err(error) => Err(error.into()),
        }
    }

    async fn delete_account(&self, id: Uuid) -> anyhow::Result<bool> {
        let client = self.pool.get().await?;
        // Una sola sentencia: atómica sin transacción explícita (ver la consulta).
        let affected = delete_account().bind(&client, &id).await?;
        Ok(affected > 0)
    }

    async fn find_by_id(&self, id: Uuid) -> anyhow::Result<Option<User>> {
        let client = self.pool.get().await?;
        let user = get_user_by_id().bind(&client, &id).opt().await?;
        Ok(user.map(|user| User {
            id: user.id,
            name: if user.last_name.is_empty() {
                user.first_name
            } else {
                format!("{} {}", user.first_name, user.last_name)
            },
        }))
    }

    async fn list(&self, query: &UserListQuery) -> anyhow::Result<Vec<UserRecord>> {
        let client = self.pool.get().await?;
        // Patrones ILIKE literales; '%' cuando el filtro está ausente.
        let first_name = contains_pattern(query.filters.first_name.as_deref());
        let last_name = contains_pattern(query.filters.last_name.as_deref());
        let has_after = query.after.is_some();
        let (after_id, after_value) = match &query.after {
            None => (Uuid::nil(), ""),
            Some(UserPosition::Id { id }) => (*id, ""),
            Some(UserPosition::FirstName { value, id } | UserPosition::LastName { value, id }) => {
                (*id, value.as_str())
            }
        };
        let page_limit = query.fetch_limit();

        // Selección cerrada de SQL generado: no se interpolan campos ni órdenes.
        // Las consultas tienen tipos de fila distintos, pero el mismo modelo de salida.
        macro_rules! page {
            ($statement:ident $(, $value:expr)?) => {
                users::$statement()
                    .bind(&client, &has_after, $( &$value, )? &after_id, &SEARCH_SCAN_BUDGET, &first_name, &last_name, &page_limit)
                    .map(|row| UserRecord { id: row.id, first_name: row.first_name.into(), last_name: row.last_name.into() })
                    .all().await?
            };
        }
        Ok(match (query.sort, query.direction) {
            (UserSort::Id, SortDirection::Asc) => page!(list_users_by_id_asc),
            (UserSort::Id, SortDirection::Desc) => page!(list_users_by_id_desc),
            (UserSort::FirstName, SortDirection::Asc) => {
                page!(list_users_by_first_name_asc, after_value)
            }
            (UserSort::FirstName, SortDirection::Desc) => {
                page!(list_users_by_first_name_desc, after_value)
            }
            (UserSort::LastName, SortDirection::Asc) => {
                page!(list_users_by_last_name_asc, after_value)
            }
            (UserSort::LastName, SortDirection::Desc) => {
                page!(list_users_by_last_name_desc, after_value)
            }
        })
    }

    async fn create(&self, user: &NewUser) -> anyhow::Result<()> {
        let client = self.pool.get().await?;
        insert_user()
            .bind(&client, &user.first_name, &user.last_name)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "postgres_repository_tests.rs"]
mod tests;
