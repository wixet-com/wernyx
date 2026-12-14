# Operations: one function for REST and MCP

An operation is an async function that a module exposes through REST, MCP or both. [`#[wernyx_resource::operation]`](crate::operation) generates the handler and the tool from it, so the input, the output, the user and the description are declared once. The table of what is derived from where is in its rustdoc; the reasons are in `docs/decisions/0001-operation-defined-once.md`.

## Writing one

One operation per module, in the module's `features/` folder, like a hand-written handler:

```rust,ignore
// products/features/create_product.rs
#[wernyx::dto]
#[derive(Debug, Deserialize, ToSchema, JsonSchema, Validate)]
#[serde(deny_unknown_fields)]
pub struct ProductCreateRequest { /* fields with their #[validate] rules */ }

/// Creates a product owned by the authenticated user.
#[wernyx_resource::operation(
    http(post = "/products", tag = "Products", response = "Product created"),
    mcp(additive),
)]
pub async fn create_product<R: ProductRepository>(
    crud: Crud<R>,
    user: Arc<AppUser>,
    request: ProductCreateRequest,
) -> Result<Product, ApplicationError> {
    crud.create(Owner::of(&*user), request.into()).await
}
```

- The body calls one use case, as a handler or a tool would: [`Crud`](crate::crud::Crud) for creating, reading, changing, deleting or listing one's own items (`crud.md`), or a method of the module's `UseCases` for any other rule. Authorization and business rules stay in the use case, so REST and MCP apply the same ones.
- The input derives `JsonSchema` next to `ToSchema` or `IntoParams`: schemars reads the same `#[validate]` rules, and the tool's schema rejects unknown fields like the HTTP input. A listing takes [`wernyx::pagination::ListQuery`] and returns `CursorPage<T>`, which implement `JsonSchema` already.
- The output derives `ToSchema` and `JsonSchema`. An operation that returns `()` responds `204` and its tool returns `{}`.
- The doc comment is written for whoever calls the operation: what it does, what it returns, when to use it. The model reads it to choose the tool, and it is the OpenAPI summary (first line) and description.

## Path parameters

Each `{segment}` of the route is an argument of the operation with the same name; the other argument, if any, is the input (the query string for `get` and `delete`, the body for the rest):

```rust,ignore
// products/features/update_product.rs
/// Changes the name or the description of one of the authenticated user's products.
///
/// Fields left out keep their value. Returns the product as it is after the change.
#[wernyx_resource::operation(
    http(patch = "/products/{id}", tag = "Products", not_found = "Product not found"),
    mcp(idempotent),
)]
pub async fn update_product<R: ProductRepository>(
    crud: Crud<R>,
    user: Arc<AppUser>,
    id: Uuid,
    changes: ProductChanges,
) -> Result<Product, ApplicationError> {
    crud.update(Owner::of(&*user), id, changes.into()).await
}
```

- REST: `PATCH /products/{id}` with `ProductChanges` as the body; `id` is a path parameter, and a malformed one answers `400 invalid_path`.
- MCP: the tool's input is `{"id": "…", "changes": {"name": "…"}}`. Without an input it is `{"id": "…"}`. Both levels reject unknown fields, and validation errors name the field as `changes.name`.

A route may have several ids; each one is the argument named after its segment, in any order, and the tool takes them all next to the input:

```rust,ignore
/// Changes the name or the price of a variant of one of the authenticated user's products.
#[wernyx_resource::operation(
    http(patch = "/products/{product_id}/variants/{id}", tag = "Products", not_found = "Variant not found"),
    mcp(idempotent),
)]
pub async fn update_product_variant<R: VariantRepository>(
    crud: Crud<R>,
    user: Arc<AppUser>,
    product_id: Uuid,
    id: Uuid,
    changes: VariantChanges,
) -> Result<Variant, ApplicationError> {
    // What `product_id` means for `id` is the function's to decide.
    todo!()
}
```

The tool's input is `{"product_id": "…", "id": "…", "changes": {…}}`, and a malformed id answers `400 invalid_path`. The operation only delivers the ids: checking that they belong together (the variant is the product's, the product the user's) is up to the function and its repository. In a module declared with `resource!`, list it in `custom`.

Name the input for the agent (`changes`, `filters`): it is a field of the tool's input. An operation that only takes the id (`get_product`, `delete_product`) has no input argument. Why it works this way: `docs/decisions/0002-path-parameters-by-name.md`.

## Composing the module

In a module declared with [`resource!`](crate::resource), list the operation in its `custom` field: it joins the generated operations in `Name::endpoints` (`resources.md`). Otherwise, the module's `router.rs` takes the generated items and returns its routes and tools together, from one state:

```rust,ignore
// products/router.rs
let crud = Crud::new(repository, signer);
let tools = Tools::new()
    .tool(features::list_products::tool::<R>(crud.clone()))
    .tool(features::create_product::tool::<R>(crud.clone()));
let router = OpenApiRouter::new()
    .routes(wernyx::routes!(
        features::list_products::handler::<R>,
        features::create_product::handler::<R>,
    ))
    .with_state(ProductsState { use_cases: UseCases::new(crud.clone()), crud, auth });
Endpoints::new(router, tools)
```

`tool` takes the operation's state; the router state provides it to `handler` through `FromRef`, as for any handler (`ProductsState` has a `crud: Crud<R>` field and derives `wernyx::FromRef`).

## Choosing what reaches agents

`mcp` is written per operation: an operation without it has no tool. Expose what an agent needs to finish a task for the user, with few tools per resource (search, detail, create, edit, delete one). Do not expose account deletion or bulk irreversible operations (`wernyx`'s decision 0011).

The kind follows the method: `get` is a read tool (`mcp:read`); the others are write tools, which need `mcp:write` and are annotated destructive and not idempotent, the cautious values. `put` and `delete` are idempotent by HTTP's definition; a `patch` that sets fields to the given values is too, and says `mcp(idempotent)`. Say `mcp(additive)` when the operation only adds data and `mcp(idempotent)` when repeating it has no further effect; `mcp(read)` for a `post` that only reads (a search with a body).

## When it does not fit

The attribute covers operations with path parameters, at most one other input and an authenticated user. Write the handler or the tool by hand, in the same module or next to it, when the operation:

- is public or has an optional user (`OptionalUser`);
- returns something other than JSON, or sets headers.

Hand-written and generated operations compose in the same router and `Tools`.

## Testing

Test the function directly for its logic, and the composed router and tools for the contract: the application's OpenAPI and `tools/list` snapshots (the reference application in `wernyx-starter` keeps them in `contract/`) show any change in what is derived. `wernyx::mcp::testing` (feature `test-util`) calls the tools with `TOKEN` (read and write) or `READ_ONLY_TOKEN`.
