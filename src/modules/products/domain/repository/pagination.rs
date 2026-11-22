//! Contrato cerrado de los campos expuestos en el listado de productos.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use super::super::model::Product;
use wx_api::pagination::{PageQuery, PaginationSpec};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProductSort {
    #[default]
    Id,
    Name,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProductFilters {
    pub user_id: Uuid,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "field", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProductPosition {
    Id { id: Uuid },
    Name { value: String, id: Uuid },
}

#[derive(Debug, Clone)]
pub struct ProductPagination;

impl PaginationSpec for ProductPagination {
    type Row = Product;
    type Sort = ProductSort;
    type Filters = ProductFilters;
    type Position = ProductPosition;

    const RESOURCE: &'static str = "products";

    fn position(row: &Product, sort: &ProductSort) -> ProductPosition {
        match sort {
            ProductSort::Id => ProductPosition::Id { id: row.id },
            ProductSort::Name => ProductPosition::Name {
                value: row.name.clone(),
                id: row.id,
            },
        }
    }

    fn position_matches(position: &ProductPosition, sort: &ProductSort) -> bool {
        match (position, sort) {
            (ProductPosition::Id { .. }, ProductSort::Id) => true,
            (ProductPosition::Name { value, .. }, ProductSort::Name) => {
                (1..=100).contains(&value.chars().count())
            }
            _ => false,
        }
    }
}

pub type ProductListQuery = PageQuery<ProductPagination>;
