//! Resource conventions on top of [`wx_api`]: one definition for a REST operation and its MCP
//! tool.
//!
//! `wx-api` provides the mechanisms every API needs and does not impose how resources are
//! built. This crate adds conventions that remove the repetition of pure CRUD resources, using
//! only `wx-api`'s public API; using it is optional, and hand-written handlers and tools keep
//! working next to it. Why it is a separate crate: decision 0010 of `wx-api`
//! (`docs/decisions/0010-resource-conventions-outside-the-core.md` in its repository).
//!
//! - [`operation`]: an async function exposed as a REST handler and as an MCP tool.
//! - [`crud`]: the use cases of a resource owned by the user, over one repository trait per
//!   operation, with the [`Owner`] built only from the authenticated user.
//!
//! See [`guides::operations`], [`guides::crud`] and [`guides::testing`].

/// Exposes an async function as a REST handler and as an MCP tool, declared once.
///
/// The function is the operation: it receives the state (usually the module's use cases), the
/// authenticated user as `Arc<User>`, the route's parameters as arguments named after them
/// (`{id}` → `id: Uuid`) and, optionally, one input, and returns
/// `Result<Output, ApplicationError>`. That is already the signature of an MCP tool, and the
/// body calls a use case, like a handler. The attribute says where it is exposed and generates,
/// in the same module:
///
/// - with `http(...)`: `handler`, a `#[wx_api::endpoint]` handler for `wx_api::routes!`, whose
///   `operationId` is the module's name;
/// - with `mcp`: `tool(state)`, the `wx_api::mcp::Tool` for `Tools::tool`, named after the
///   module too.
///
/// One operation per module, as with hand-written handlers. The doc comment is required with
/// `mcp`: it is the tool's description and, on the handler, the OpenAPI summary and
/// description.
///
/// ```
/// use std::sync::Arc;
/// use wx_api::application::ApplicationError;
/// # #[derive(Clone)] struct User { id: uuid::Uuid }
/// # impl wx_api::auth::AuthenticatedUser for User {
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
///     #[wx_resource::operation(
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
/// let tools = wx_api::mcp::Tools::new().tool(delete_product::tool(UseCases));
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
/// | Input | `get`/`delete` → `ValidatedQuery`; others → `ValidatedJson` | The same type, as a JSON object; with path parameters, a field named after the argument; [`wx_api::mcp::NoInput`] without input |
/// | Output | `Json<Output>`, `201` for `post`, `200` otherwise; `204` for `()` (`status = 202` to change it) | `Output`; [`Done`] (`{}`) for `()` |
/// | Kind | — | `get` reads; other methods write (`mcp:write`), `put` and `delete` idempotent; `mcp(read)` for a read-only `post`, `mcp(additive)` for a create |
///
/// Other arguments: `http(tag = "...", response = "...", forbidden = "...", not_found = "...",
/// conflict = "...")` document the success response and the application errors, and
/// `mcp(title = "...")` sets the tool's title. Without `http`, `mcp(read)` or `mcp(write)` says
/// the kind. Misuse does not compile, with the reason:
///
/// ```compile_fail
/// # use std::sync::Arc;
/// # use wx_api::application::ApplicationError;
/// # #[derive(Clone)] struct User;
/// # #[derive(Clone)] struct UseCases;
/// /// Lists products.
/// #[wx_resource::operation(http(get = "/products"), mcp(write))] // error: a `get` operation does not change data
/// async fn list_products(use_cases: UseCases, user: Arc<User>) -> Result<(), ApplicationError> {
///     Ok(())
/// }
/// ```
///
/// See [`guides::operations`].
pub use wx_resource_macros::operation;

pub mod crud;
mod owner;

pub use owner::{Owner, Scoped};

#[cfg(feature = "test-util")]
pub mod testing;

/// Output of the MCP tool of an operation that returns nothing (HTTP `204`): the empty object
/// `{}`, because a tool's output is always an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, wx_api::schemars::JsonSchema)]
#[schemars(crate = "wx_api::schemars")]
pub struct Done {}

/// Guides of the crate, from `docs/`.
pub mod guides {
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

    /// The last segment of a `module_path!()`: the module's name, as `wx_api` names the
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
