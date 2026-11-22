//! Contrato cerrado de los campos expuestos por el repositorio de usuarios.
//! Añadir columnas al modelo o a la tabla no las expone automáticamente.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use super::super::model::UserRecord;
use wx_api::pagination::{PageQuery, PaginationSpec};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum UserSort {
    #[default]
    Id,
    FirstName,
    LastName,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserFilters {
    pub first_name: Option<String>,
    pub last_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "field", rename_all = "snake_case", deny_unknown_fields)]
pub enum UserPosition {
    Id { id: Uuid },
    FirstName { value: String, id: Uuid },
    LastName { value: String, id: Uuid },
}

#[derive(Debug, Clone)]
pub struct UserPagination;

impl PaginationSpec for UserPagination {
    type Row = UserRecord;
    type Sort = UserSort;
    type Filters = UserFilters;
    type Position = UserPosition;

    const RESOURCE: &'static str = "users";

    fn position(row: &UserRecord, sort: &UserSort) -> UserPosition {
        match sort {
            UserSort::Id => UserPosition::Id { id: row.id },
            UserSort::FirstName => UserPosition::FirstName {
                value: row.first_name.clone(),
                id: row.id,
            },
            UserSort::LastName => UserPosition::LastName {
                value: row.last_name.clone(),
                id: row.id,
            },
        }
    }

    fn position_matches(position: &UserPosition, sort: &UserSort) -> bool {
        match (position, sort) {
            (UserPosition::Id { .. }, UserSort::Id) => true,
            (UserPosition::FirstName { value, .. }, UserSort::FirstName) => {
                (1..=100).contains(&value.chars().count())
            }
            (UserPosition::LastName { value, .. }, UserSort::LastName) => {
                value.chars().count() <= 100
            }
            _ => false,
        }
    }
}

pub type UserListQuery = PageQuery<UserPagination>;
