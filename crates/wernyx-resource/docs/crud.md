# CRUD

`wernyx_resource::crud` gives a resource owned by the user its use cases: create, get, update, delete and list one's own items, each scoped by the owner, with `NotFound` for what is missing or belongs to someone else and listings whose cursor is bound to the owner. The repository implements one trait per operation with Cornucopia (or any SQL); the operations call `Crud<R>` and nothing else is written for them. Read `operations.md` first: these are the use cases that `#[wernyx_resource::operation]` functions call. A module whose operations are only `Crud` calls does not write them: [`resource!`](crate::resource) generates them (`resources.md`).

## The owner

`Owner` is the authenticated user as the owner of what an operation reaches. It is built only with `Owner::of(&*user)`: there is no conversion from a `Uuid` and no `Deserialize`, so an id from the path, the query or the body cannot be passed as the owner; it does not compile. Every repository method takes it and scopes its SQL with `owner.id()`.

```rust,ignore
#[wernyx_resource::operation(
    http(get = "/products/{id}", tag = "Products", response = "Owned product", not_found = "Product not found"),
    mcp
)]
pub async fn get_product<R: ProductRepository>(
    crud: Crud<R>,
    user: Arc<AppUser>,
    id: Uuid,
) -> Result<Product, ApplicationError> {
    crud.get(Owner::of(&*user), id).await
}
```

## The repository

`Resource` names the item; each operation the resource has is a trait on the repository. A resource implements only those it has: `Crud<R>` offers `create` only if `R: Create`, and so on.

| Trait | Method | `Crud` returns |
|---|---|---|
| `Create` (`type New`) | `create(owner, &New) -> Item` | the item |
| `Get` | `get(owner, id) -> Option<Item>` | the item, or `NotFound` for `None` |
| `Update` (`type Changes`) | `update(owner, id, &Changes) -> Option<Item>` | the item after the change, or `NotFound` |
| `Delete` | `delete(owner, id) -> bool` | `()`, or `NotFound` for `false` (also when already deleted) |
| `List` (`type Pagination`, `type Filters`) | `list(&PageQuery<Pagination>) -> Vec<Item>` | a `CursorPage<Item>` |

The SQL scopes every statement by the owner (`WHERE id = :id AND user_id = :user_id`), so a missing item and another owner's item are the same `None`/`false`: an operation does not reveal what exists for other users. The methods return `anyhow::Result`; a database error becomes `500`, or `503` when PostgreSQL is unavailable, as everywhere in `wernyx`.

```rust,ignore
impl Resource for PostgresProductRepository {
    type Item = Product;
}

impl Get for PostgresProductRepository {
    #[tracing::instrument(name = "products.get", skip_all, fields(db.system.name = "postgresql"))]
    async fn get(&self, owner: Owner, id: Uuid) -> anyhow::Result<Option<Product>> {
        let client = self.pool.get().await?;
        Ok(database::queries::products::get_product()
            .bind(&client, &id, &owner.id())
            .opt()
            .await?
            .map(Product::from))
    }
}
```

The module's repository port is the traits it needs plus its own methods:

```rust,ignore
pub trait ProductRepository:
    Resource<Item = Product>
    + Create<New = NewProduct>
    + Get
    + Update<Changes = ProductChanges>
    + Delete
    + List<Pagination = ProductPagination, Filters = ProductFilters>
{
    fn count_by_owner(&self, owner: Owner) -> impl Future<Output = anyhow::Result<i64>> + Send;
}
```

## Listings bound to the owner

A listing's specification (`wernyx::keyset!`) takes `filters: Scoped<ProductFilters>`:

```rust,ignore
wernyx::keyset! {
    pub ProductPagination {
        row: Product,
        resource: "products",
        filters: Scoped<ProductFilters>,
        id: Uuid,
        sort: { name: String },
    }
}
```

Here `ProductFilters` holds only the client's filters (never the owner). `Crud::list(owner, page, filters)` wraps them with the owner before signing, so the cursor carries the owner, and a cursor issued to one user, or with other filters or order, is rejected (`400 invalid_cursor`) for another request. The repository reads the owner from `query.filters.owner()` and the filters from `query.filters.filters()`:

```rust,ignore
impl List for PostgresProductRepository {
    type Pagination = ProductPagination;
    type Filters = ProductFilters;

    async fn list(&self, query: &ProductListQuery) -> anyhow::Result<Vec<Product>> {
        let user_id = query.filters.owner().id();
        let name = query.filters.filters().name.as_deref().unwrap_or("");
        // the stable-plan SQL of `wernyx::guides::pagination`, scoped by `user_id`
    }
}
```

The operation passes the DTO's filters as the domain filters:

```rust,ignore
pub async fn list_products<R: ProductRepository>(
    crud: Crud<R>,
    user: Arc<AppUser>,
    query: ListProductsRequest,
) -> Result<CursorPage<Product>, ApplicationError> {
    let filters = ProductFilters { name: query.filters.name };
    crud.list(Owner::of(&*user), query.page, filters).await
}
```

`Scoped` deserializes only to check a signed cursor against the current request: the cursor's owner is compared with the authenticated one, never used in its place.

## Rules beyond ownership

`Crud` covers what only depends on the owner. A rule beyond that (a parent in the path that must be the user, a limit, a check against another module) goes in the module's `UseCases`, which holds the `Crud` and calls it after the rule:

```rust,ignore
pub struct UseCases<R> {
    crud: Crud<R>,
}

impl<R: ProductRepository> UseCases<R> {
    pub fn new(crud: Crud<R>) -> Self {
        Self { crud }
    }

    pub async fn list_user_products(
        &self,
        owner: Owner,
        parent_id: Uuid,
        page: PageRequest<ProductSort>,
        filters: ProductFilters,
    ) -> Result<CursorPage<Product>, ApplicationError> {
        if owner.id() != parent_id {
            return Err(ApplicationError::NotFound);
        }
        self.crud.list(owner, page, filters).await
    }
}
```

The module builds one `Crud` and shares it: a field of the router state for the generated handlers, the tools' state, and the `UseCases`:

```rust,ignore
#[derive(Clone, wernyx::FromRef)]
pub struct ProductsState<R> {
    crud: Crud<R>,
    use_cases: UseCases<R>,
    auth: AuthService<AppUser>,
}

let crud = Crud::new(repository, signer);
router.with_state(ProductsState { use_cases: UseCases::new(crud.clone()), crud, auth })
// and the tools from the same value: features::get_product::tool::<R>(crud.clone())
```

## When it does not fit

- A resource that is not owned by a user (global catalogues, the users themselves): write its use cases by hand, as before.
- Items under one of the user's items (a product's variants): [`CreateIn`](crate::crud::CreateIn) and [`ListIn`](crate::crud::ListIn), declared with `resource!`'s `parent` (`resources.md`). The child keeps its own owner column.
- Shared ownership (teams): not covered yet; write the use cases by hand and keep the scope in SQL.
- An operation that must be atomic with another module: a hand-written use case with `wernyx::database` transactions.
