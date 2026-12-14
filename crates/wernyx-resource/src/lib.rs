//! Resource conventions on top of [`wernyx`]: one definition for a REST operation and its MCP
//! tool.
//!
//! `wernyx` provides the mechanisms every API needs and does not impose how resources are
//! built. This crate adds conventions that remove the repetition of pure CRUD resources, using
//! only `wernyx`'s public API; using it is optional, and hand-written handlers and tools keep
//! working next to it. Why it is a separate crate: decision 0010 of `wernyx`
//! (`crates/wernyx/docs/decisions/0010-resource-conventions-outside-the-core.md`).
//!
//! - [`operation`]: an async function exposed as a REST handler and as an MCP tool.
//! - [`crud`]: the use cases of a resource owned by the user, over one repository trait per
//!   operation, with the [`Owner`] built only from the authenticated user.
//! - [`singular`]: the use cases of a resource with one item per user (a profile), keyed by the
//!   [`Owner`] alone.
//! - [`resource!`]: a resource declared once; its CRUD operations are generated and composed
//!   with the module's custom ones. A `singular` one has its operations at its path, with no id.
//!
//! See [`guides::resources`], [`guides::operations`], [`guides::crud`] and [`guides::testing`].

/// Exposes an async function as a REST handler and as an MCP tool, declared once.
///
/// The function is the operation: it receives the state (usually the module's use cases), the
/// authenticated user as `Arc<User>`, the route's parameters as arguments named after them
/// (`{id}` → `id: Uuid`) and, optionally, one input, and returns
/// `Result<Output, ApplicationError>`. That is already the signature of an MCP tool, and the
/// body calls a use case, like a handler. The attribute says where it is exposed and generates,
/// in the same module:
///
/// - with `http(...)`: `handler`, a `#[wernyx::endpoint]` handler for `wernyx::routes!`, whose
///   `operationId` is the module's name;
/// - with `mcp`: `tool(state)`, the `wernyx::mcp::Tool` for `Tools::tool`, named after the
///   module too.
///
/// One operation per module, as with hand-written handlers. The doc comment is required with
/// `mcp`: it is the tool's description and, on the handler, the OpenAPI summary and
/// description.
///
/// ```
/// use std::sync::Arc;
/// use wernyx::application::ApplicationError;
/// # #[derive(Clone)] struct User { id: uuid::Uuid }
/// # impl wernyx::auth::AuthenticatedUser for User {
/// #     fn id(&self) -> uuid::Uuid { self.id }
/// #     fn email(&self) -> &str { "" }
/// # }
/// # #[derive(Clone)] struct UseCases;
/// # impl UseCases {
/// #     async fn delete_product(&self, _: uuid::Uuid, _: uuid::Uuid) -> Result<(), ApplicationError> { Ok(()) }
/// # }
///
/// mod delete_product {
///     use super::*;
///
///     /// Deletes one of the user's products by id. Deleting it again answers `not_found`.
///     #[wernyx_resource::operation(
///         http(delete = "/products/{id}", tag = "Products", not_found = "Product not found"),
///         mcp,
///     )]
///     pub async fn delete_product(
///         use_cases: UseCases,
///         user: Arc<User>,
///         id: uuid::Uuid,
///     ) -> Result<(), ApplicationError> {
///         use_cases.delete_product(user.id, id).await
///     }
/// }
///
/// // `DELETE /products/{id}`: path input, `204`, `404` documented, `bearerAuth` required.
/// // MCP `delete_product`: `{"id": "…"}` as input, `{}` as output, a destructive and idempotent
/// // write tool that needs `mcp:write`.
/// # fn main() {
/// let tools = wernyx::mcp::Tools::new().tool(delete_product::tool(UseCases));
/// # let _ = tools;
/// # }
/// ```
///
/// What is derived and from where:
///
/// | | REST (`http(...)`) | MCP (`mcp`) |
/// |---|---|---|
/// | Name | `operationId`: the module's name | The module's name; `mcp(name = "...")` |
/// | Description | Doc comment (summary and description) | Doc comment |
/// | User | `CurrentUser<User>` (`bearerAuth` required) | The token's user |
/// | Path parameters | Arguments named after the route's `{segments}`, in `ValidatedPath` | Fields of the tool's input |
/// | Input | `get`/`delete` → `ValidatedQuery`; others → `ValidatedJson` | The same type, as a JSON object; with path parameters, a field named after the argument; [`wernyx::mcp::NoInput`] without input |
/// | Output | `Json<Output>`, `201` for `post`, `200` otherwise; `204` for `()` (`status = 202` to change it) | `Output`; [`Done`] (`{}`) for `()` |
/// | Kind | — | `get` reads; other methods write (`mcp:write`), `put` and `delete` idempotent; `mcp(read)` for a read-only `post`, `mcp(additive)` for a create |
///
/// Other arguments: `http(tag = "...", response = "...", forbidden = "...", not_found = "...",
/// conflict = Code)` document the success response and the application errors (`conflict` takes
/// the [`ConflictCode`](wernyx::application::ConflictCode) the operation returns, or a tuple of
/// them, so the `409` lists their codes and messages), and
/// `mcp(title = "...")` sets the tool's title. Without `http`, `mcp(read)` or `mcp(write)` says
/// the kind. Misuse does not compile, with the reason:
///
/// ```compile_fail
/// # use std::sync::Arc;
/// # use wernyx::application::ApplicationError;
/// # #[derive(Clone)] struct User;
/// # #[derive(Clone)] struct UseCases;
/// /// Lists products.
/// #[wernyx_resource::operation(http(get = "/products"), mcp(write))] // error: a `get` operation does not change data
/// async fn list_products(use_cases: UseCases, user: Arc<User>) -> Result<(), ApplicationError> {
///     Ok(())
/// }
/// ```
///
/// See [`guides::operations`].
pub use wernyx_resource_macros::operation;

/// Declares a resource owned by the user once: the CRUD operations it lists are generated, and
/// the module's custom operations are composed with them into one router and one set of MCP
/// tools.
///
/// ```
/// # use std::sync::{Arc, Mutex};
/// # use serde::{Deserialize, Serialize};
/// # use wernyx::{anyhow, auth::{AuthService, AuthenticatedUser}, pagination::CursorSigner, uuid::Uuid};
/// # use wernyx_resource::{Owner, ResourceState, crud::{Create, Crud, Delete, Get, Resource}};
/// # #[derive(Clone)] pub struct User(Uuid);
/// # impl AuthenticatedUser for User {
/// #     fn id(&self) -> Uuid { self.0 }
/// #     fn email(&self) -> &str { "" }
/// # }
/// #[derive(Clone, Serialize, utoipa::ToSchema, schemars::JsonSchema)]
/// pub struct Note { id: Uuid, text: String }
///
/// #[wernyx::dto]
/// #[derive(Deserialize, utoipa::ToSchema, schemars::JsonSchema, validator::Validate)]
/// #[serde(deny_unknown_fields)]
/// pub struct NewNote {
///     #[validate(length(min = 1, max = 100))]
///     text: String,
/// }
///
/// /// The repository implements the traits of the operations the resource has, and no others.
/// #[derive(Clone, Default)]
/// pub struct MemoryNotes(Arc<Mutex<Vec<(Owner, Note)>>>);
/// # impl Resource for MemoryNotes { type Item = Note; }
/// # impl Create for MemoryNotes {
/// #     type New = NewNote;
/// #     async fn create(&self, owner: Owner, new: &NewNote) -> anyhow::Result<Note> {
/// #         let note = Note { id: Uuid::from_u128(1), text: new.text.clone() };
/// #         self.0.lock().unwrap().push((owner, note.clone()));
/// #         Ok(note)
/// #     }
/// # }
/// # impl Get for MemoryNotes {
/// #     async fn get(&self, owner: Owner, id: Uuid) -> anyhow::Result<Option<Note>> {
/// #         Ok(self.0.lock().unwrap().iter().find(|(o, n)| *o == owner && n.id == id).map(|(_, n)| n.clone()))
/// #     }
/// # }
/// # impl Delete for MemoryNotes {
/// #     async fn delete(&self, owner: Owner, id: Uuid) -> anyhow::Result<bool> {
/// #         let mut notes = self.0.lock().unwrap();
/// #         let before = notes.len();
/// #         notes.retain(|(o, n)| !(*o == owner && n.id == id));
/// #         Ok(notes.len() < before)
/// #     }
/// # }
///
/// wernyx_resource::resource! {
///     /// The user's notes: no listing and no changes.
///     pub Notes<R: Create + Get + Delete>: Note {
///         path: "/notes",
///         user: User,
///         operations: [create(NewNote), get, delete],
///     }
/// }
///
/// # fn main() {
/// # let auth: AuthService<User> = wernyx::auth::testing::anonymous();
/// let state = ResourceState::new(Crud::new(MemoryNotes::default(), CursorSigner::from_key([1; 32])), auth);
/// let (router, tools) = Notes::endpoints(state).into_parts();
/// let (_router, openapi) = router.split_for_parts();
/// // `POST /notes`, `GET /notes/{id}` and `DELETE /notes/{id}`; tools `create_note`,
/// // `get_note` and `delete_note`.
/// assert!(openapi.paths.paths.contains_key("/notes/{id}"));
/// # let _ = tools;
/// # }
/// ```
///
/// The declaration:
///
/// | Field | |
/// |---|---|
/// | `Name<R: Bounds>: Item` | The resource's plural name (`Products`) and its item, the operations' output (`Product`): they name the operations (`list_products`, `get_product`) and their default texts. `R` is the repository; its bounds cover the custom operations. |
/// | `singular Name<R: Bounds>: Item` | A resource with one item per user (`singular ProfileResource<R>: Profile`): its operations are at `path` with no id, named after the item (`get_profile`), over [`singular`]'s traits and [`Singular`](singular::Singular); `list` is not available. The name must differ from the item's. |
/// | `path` | The collection: `"/products"`. Item operations add `/{id}`. |
/// | `parent` | The route of the owner's parent the collection lives in: `"/products/{product_id}"`, ending with its only parameter, named after the parent. `list` and `create` are under it (`/products/{product_id}/variants`), over [`ListIn`](crud::ListIn) and [`CreateIn`](crud::CreateIn), and answer `404` for a missing parent or another user's; the item's own operations stay at `path/{id}`. Not for a singular resource. |
/// | `tag` | The OpenAPI tag; the plural name by default. |
/// | `user` | The authenticated user's type. |
/// | `state` | The router's state, which also builds the tools: it provides `Crud<R>` (`Singular<R>` for a singular resource) and `AuthService<User>` through `FromRef`, and whatever the custom operations take. [`ResourceState`] by default ([`SingularState`] for a singular resource). |
/// | `operations` | The generated operations, in this order in the tools: `list(Filters, pagination = Pagination)`, `get`, `create(Input)`, `update(Input)`, `delete`. Only those listed exist. |
/// | `custom` | Modules of `#[wernyx_resource::operation]` functions, with the function's type arguments: `[features::share_product<R>]`. |
///
/// What each generated operation is:
///
/// | Operation | REST | MCP | Calls | Repository needs |
/// |---|---|---|---|---|
/// | `list(F, pagination = P)` | `GET /products`, query `ListQuery<P::Sort, F>` | read | [`Crud::list`](crud::Crud::list) | [`List`](crud::List) with `Pagination = P` and `Filters: From<F>` |
/// | `get` | `GET /products/{id}`, `404` | read | [`Crud::get`](crud::Crud::get) | [`Get`](crud::Get) |
/// | `create(I)` | `POST /products`, body `I`, `201` | write, additive | [`Crud::create`](crud::Crud::create) | [`Create`](crud::Create) whose `New: From<I>` |
/// | `update(I)` | `PATCH /products/{id}`, body `I`, `404` | write, idempotent | [`Crud::update`](crud::Crud::update) | [`Update`](crud::Update) whose `Changes: From<I>` |
/// | `delete` | `DELETE /products/{id}`, `204`, `404` | write, idempotent | [`Crud::delete`](crud::Crud::delete) | [`Delete`](crud::Delete) |
/// | `delete(in_use)` | the same, and `409 in_use` while other items reference it | write | [`Crud::delete`](crud::Crud::delete) | [`Delete`](crud::Delete) answering [`InUse`](crud::InUse) |
///
/// With a `parent`, `list` is `GET /products/{product_id}/variants` calling
/// [`Crud::list_in`](crud::Crud::list_in), and `create(I)` is `POST
/// /products/{product_id}/variants` calling [`Crud::create_in`](crud::Crud::create_in); their
/// tools take the parent's id next to their input (`{"product_id": …, "variant": {…}}`).
///
/// A singular resource's `get`, `update(I)` and `delete` are at `path` (`GET /me/profile`) and
/// answer `404` when the user has no item; its `create(I)` answers `409 already_exists` when
/// the user has one.
///
/// Each one is a module named after it (`get_product`) next to the declaration, with the
/// function, its `handler` and its `tool`, as a hand-written `#[wernyx_resource::operation]`; the
/// module imports the declaration's names with `use super::*`. A doc comment on an operation
/// replaces its default description. An operation with other rules is not listed: write it as
/// a custom operation, with the same name if it replaces a generated one.
///
/// It generates `Name::endpoints(state)`, the [`Endpoints`](wernyx::mcp::Endpoints) the
/// module's `router.rs` returns: the `OpenApiRouter` of every operation and the MCP tools of
/// those that have one, built from the same state. `Name::router(state)` and
/// `Name::tools(&state)` are each half, for a module that composes them with others by hand.
/// Misuse does not compile:
///
/// ```compile_fail
/// # #[derive(Clone)] struct User;
/// # struct Note;
/// wernyx_resource::resource! {
///     pub Notes<R>: Note {
///         path: "/notes",
///         user: User,
///         operations: [get(Uuid)], // error: `get` takes no input: the item's id comes from the path
///     }
/// }
/// ```
///
/// See [`guides::resources`].
pub use wernyx_resource_macros::resource;

pub mod crud;
mod owner;
pub mod singular;
mod state;

pub use owner::{Owner, Scoped, ScopedIn};
pub use state::{ResourceState, SingularState};

#[cfg(feature = "test-util")]
pub mod testing;

/// Output of the MCP tool of an operation that returns nothing (HTTP `204`): the empty object
/// `{}`, because a tool's output is always an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, wernyx::schemars::JsonSchema)]
#[schemars(crate = "wernyx::schemars")]
pub struct Done {}

/// Guides of the crate, from `docs/`.
pub mod guides {
    #[doc = include_str!("../docs/resources.md")]
    pub mod resources {}

    #[doc = include_str!("../docs/operations.md")]
    pub mod operations {}

    #[doc = include_str!("../docs/crud.md")]
    pub mod crud {}

    #[doc = include_str!("../docs/testing.md")]
    pub mod testing {}
}

/// Used by the generated code; not part of the public API.
#[doc(hidden)]
pub mod __private {
    /// The generated input types derive serde's traits through this path, so an application
    /// does not need serde under that name.
    pub use serde;

    /// The last segment of a `module_path!()`: the module's name, as `wernyx` names the
    /// operation of a `handler` function.
    pub fn module_name(path: &'static str) -> &'static str {
        path.rsplit("::").next().unwrap_or(path)
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn module_names_are_the_last_segment() {
            assert_eq!(
                super::module_name("app::products::list_products"),
                "list_products"
            );
            assert_eq!(super::module_name("app"), "app");
        }
    }
}
