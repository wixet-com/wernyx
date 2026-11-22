use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Product {
    pub id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    pub description: String,
}

/// Datos ya normalizados y validados en la frontera HTTP.
#[derive(Debug)]
pub struct NewProduct {
    pub name: String,
    pub description: String,
}
