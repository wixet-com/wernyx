# Resources: CRUD declared once

A resource owned by the user is declared once with [`resource!`](crate::resource). The CRUD operations it lists are generated, and the module's custom operations are composed with them into one router and one set of MCP tools. The table of what each operation is lives in its rustdoc; the reasons are in `docs/decisions/0005-resource-declared-once.md`.

## A full CRUD

```rust,ignore
// products/features/mod.rs
pub mod duplicate_product;
pub mod list_user_products;
mod requests;

pub use requests::{ListProductsFilters, ListProductsRequest, ProductCreateRequest, ProductUpdateRequest};

use super::{domain::{model::Product, repository::{ProductRepository, ProductSort}}, router::ProductsState};
use crate::modules::users::api::AppUser;

wernyx_resource::resource! {
    /// The authenticated user's products.
    pub Products<R: ProductRepository>: Product {
        path: "/products",
        user: AppUser,
        state: ProductsState<R>,
        operations: [
            /// Lists the authenticated user's products, optionally filtered by part of the name.
            ///
            /// Returns one page; pass its `next_cursor` as `after`, with the same filters and
            /// order, to get the next one.
            list(ListProductsFilters, pagination = ProductPagination),
            get,
            create(ProductCreateRequest),
            update(ProductUpdateRequest),
            delete,
        ],
        custom: [duplicate_product<R>, list_user_products<R>],
    }
}
```

- `GET /products`, `GET /products/{id}`, `POST /products`, `PATCH /products/{id}` and `DELETE /products/{id}`, with their OpenAPI, the `bearerAuth` security and the `404` of each item operation.
- The tools `list_products`, `get_product`, `create_product`, `update_product` and `delete_product`, plus those of the custom operations.
- `Products::endpoints(state)`, which `router.rs` returns: the routes and the tools, built from the same state (`wernyx::mcp::Endpoints`). `Products::router(state)` and `Products::tools(&state)` are each half.

The names come from the declaration: `Products` is the plural (`list_products`, "the authenticated user's products") and `Product` the singular (`get_product`, "Product not found"). Write the doc comment of an operation only when its default text says too little: the default of `list` does not know the filters.

The inputs are the module's DTOs (`#[wernyx::dto]` with their `#[validate]` rules). The repository's associated types are reached with `From`: `NewProduct: From<ProductCreateRequest>`, `ProductChanges: From<ProductUpdateRequest>` and `ProductFilters: From<ListProductsFilters>`. A module whose domain does not need its own types sets them to the DTOs, and the conversion is the identity.

## A partial CRUD

Only the listed operations exist, and the repository implements only their traits:

```rust,ignore
wernyx_resource::resource! {
    /// Tags, read-only.
    pub Tags<R: Get + List>: Tag {
        path: "/tags",
        user: AppUser,
        operations: [list(ListTagsFilters, pagination = TagPagination), get],
    }
}
```

Without `state`, the state is [`ResourceState`](crate::ResourceState) (`Crud<R>` and the `AuthService`): `Tags::endpoints(ResourceState::new(crud, auth))`.

## A singular resource

A resource with one item per user (a profile, settings) is declared `singular`: its operations are at `path` itself, with no id, and the authenticated user is the only key. It has `get`, `create(Input)`, `update(Input)` and `delete`, any subset of them, and no `list`:

```rust,ignore
wernyx_resource::resource! {
    /// The authenticated user's profile, created when the account is.
    pub singular ProfileResource<R: ProfileRepository>: Profile {
        path: "/me/profile",
        user: AppUser,
        operations: [get, update(ProfileUpdateRequest)],
    }
}
```

| Operation | REST | MCP | Answers |
|---|---|---|---|
| `get` | `GET /me/profile` | read, no arguments | `404 not_found` when the user has none |
| `create(I)` | `POST /me/profile`, body `I`, `201` | write, additive | `409 already_exists` when the user has one |
| `update(I)` | `PATCH /me/profile`, body `I` | write, idempotent | `404 not_found` when the user has none |
| `delete` | `DELETE /me/profile`, `204` | write | `404 not_found` when the user has none |

The operations are named after the item (`get_profile`, `update_profile`) and so is the default tag (`Profile`); the resource's name is only the type of `endpoints`, `router` and `tools`, and it must differ from the item's, which it would hide. The repository implements the traits of [`singular`](crate::singular) (`Get`, `Create`, `Update`, `Delete`, keyed by the `Owner` alone) and the use cases are [`Singular`](crate::singular::Singular). Without `state`, the state is [`SingularState`](crate::SingularState): `ProfileResource::endpoints(SingularState::new(Singular::new(repository), auth))`. A custom state provides `Singular<R>`.

The table makes the owner unique (the user as the primary key, or a `UNIQUE` column), and the create is one statement that adds nothing when the user already has an item (`INSERT … ON CONFLICT (user_id) DO NOTHING RETURNING …`), so two concurrent creates make one item and the second answers `already_exists`. No input names an item or an owner, so there is no other user's item to reach: isolation does not depend on a check in each query.

## A nested collection

A collection whose items belong to one of the user's items (a product's variants, a folder's tasks) declares the parent's route in `parent`. `list` and `create` are under the parent; the item's own operations stay at `path/{id}`, because an item's id already names it (shallow nesting):

```rust,ignore
wernyx_resource::resource! {
    /// The variants of the authenticated user's products.
    pub Variants<R: VariantRepository>: Variant {
        parent: "/products/{product_id}",
        path: "/variants",
        user: AppUser,
        operations: [
            list(ListVariantsFilters, pagination = VariantPagination),
            get,
            create(VariantCreateRequest),
            update(VariantUpdateRequest),
            delete,
        ],
    }
}
```

| Operation | REST | MCP input | Repository needs |
|---|---|---|---|
| `list(F, pagination = P)` | `GET /products/{product_id}/variants` | `{"product_id": …, "query": {…}}` | [`ListIn`](crate::crud::ListIn), its filters [`ScopedIn`](crate::ScopedIn) |
| `create(I)` | `POST /products/{product_id}/variants`, `201` | `{"product_id": …, "variant": {…}}` | [`CreateIn`](crate::crud::CreateIn) |
| `get`, `update(I)`, `delete` | `/variants/{id}` | `{"id": …}` | [`Get`](crate::crud::Get), [`Update`](crate::crud::Update), [`Delete`](crate::crud::Delete), as any collection |

The parent's path ends with its id, its only parameter, named after it (`{product_id}`): the default texts call the parent by that name ("Lists the variants of a product of the authenticated user", `404` "Product not found"). Listing or creating under a missing parent or another user's answers `404 not_found`, as a missing item does.

The child has its own owner column, like any owned item, so its `get`, `update` and `delete` are scoped by the owner without a join. The table guarantees that the child's owner is the parent's, with a composite foreign key to a unique `(id, user_id)` of the parent:

```sql
CREATE TABLE product_variants (
    id UUID PRIMARY KEY DEFAULT uuidv7(),
    product_id UUID NOT NULL,
    user_id UUID NOT NULL,
    -- …
    CONSTRAINT product_variants_product_fkey FOREIGN KEY (product_id, user_id)
        REFERENCES products (id, user_id)
);
```

The create is one statement that adds nothing when the parent is not the owner's (`INSERT … SELECT … WHERE EXISTS (SELECT 1 FROM products WHERE id = :product_id AND user_id = :user_id) RETURNING …`): `None` answers `404`. The listing returns `None` when the parent is not the owner's, so an empty parent (`[]`) and another user's (`404`) are told apart; its cursor is bound to the owner and the parent, and a cursor of one parent is rejected under another (`400`).

### Deleting a parent that has children

The parent's foreign key restricts deletion (no `ON DELETE CASCADE`): deleting a product with variants would silently delete data the client did not name. The parent's repository answers [`InUse`](crate::crud::InUse) when the delete breaks a reference, and declaring its delete `delete(in_use)` documents the conflict:

```rust,ignore
// The parent's resource: `operations: [..., delete(in_use)]`.
impl Delete for PostgresProductRepository {
    async fn delete(&self, owner: Owner, id: Uuid) -> anyhow::Result<bool> {
        match queries::delete_product(&client, owner.id(), id).await {
            Ok(deleted) => Ok(deleted > 0),
            Err(error) if wernyx::database::is_referenced(&error) => Err(InUse.into()),
            Err(error) => Err(error.into()),
        }
    }
}
```

`Crud::delete` answers it as `409 in_use`. The client deletes the children first; deleting the user's account deletes the children before the parents, in one transaction.

## Custom operations

An operation with rules beyond ownership is written with [`#[wernyx_resource::operation]`](crate::operation), in its own module as usual, and listed in `custom` with the function's type arguments. It shares the router, the OpenAPI document and the tools with the generated ones, and its path can be anything, also under an item:

```rust,ignore
// products/features/duplicate_product.rs
/// Creates a copy of one of the authenticated user's products and returns the copy.
///
/// A missing product and another user's product both answer `not_found`.
#[wernyx_resource::operation(
    http(post = "/products/{id}/duplicate", tag = "Products", response = "Copy created", not_found = "Product not found"),
    mcp(additive)
)]
pub async fn duplicate_product<R: ProductRepository>(
    use_cases: UseCases<R>,
    user: Arc<AppUser>,
    id: Uuid,
) -> Result<Product, ApplicationError> {
    use_cases.duplicate(Owner::of(&*user), id).await
}
```

Its state comes from the resource's `state` through `FromRef`; a module whose custom operations take its `UseCases` declares a state with them:

```rust,ignore
#[derive(Clone, wernyx::FromRef)]
pub struct ProductsState<R> {
    crud: Crud<R>,
    use_cases: UseCases<R>,
    auth: AuthService<AppUser>,
}
```

To give a generated operation other rules, remove it from `operations` and write it as a custom operation with the same name (`create_product`): the contract does not change.

## Checking it

The declaration changes what clients and agents see, so it is checked like hand-written operations: the application's OpenAPI and `tools/list` snapshots show any change, and [`testing::OwnedResource`](crate::testing::OwnedResource) (feature `test-util`) checks the ownership of every operation it finds (`testing.md`). `OwnedResource` checks collections, nested ones with [`parent`](crate::testing::OwnedResource::parent); for a singular resource, `wernyx::auth::testing::assert_user_required` checks that every operation needs a linked user, and the module's tests check each operation with two users.
