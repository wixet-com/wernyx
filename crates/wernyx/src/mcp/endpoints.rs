//! A module's routes and MCP tools, composed together.

use utoipa_axum::router::OpenApiRouter;

use super::Tools;
use crate::auth::AuthenticatedUser;

/// What a module exposes: its routes, with their OpenAPI, and its MCP tools.
///
/// A module builds its state once and returns both from it, so the REST operations and the
/// tools always share the same use cases; bootstrap joins the modules' endpoints with
/// [`merge`](Self::merge) and splits them with [`into_parts`](Self::into_parts) for
/// [`Application::from_router`](crate::Application::from_router) and
/// [`Resources::mcp`](crate::Resources::mcp).
///
/// ```
/// # #[derive(Clone, serde::Serialize, schemars::JsonSchema)]
/// # struct User { id: uuid::Uuid, email: String }
/// # impl wernyx::auth::AuthenticatedUser for User {
/// #     fn id(&self) -> uuid::Uuid { self.id }
/// #     fn email(&self) -> &str { &self.email }
/// # }
/// use wernyx::mcp::{Endpoints, Tools};
/// use wernyx::utoipa_axum::router::OpenApiRouter;
///
/// fn orders() -> Endpoints<User> {
///     Endpoints::new(OpenApiRouter::new(), Tools::new())
/// }
///
/// /// A module without tools.
/// fn reports() -> Endpoints<User> {
///     Endpoints::from_router(OpenApiRouter::new())
/// }
///
/// let (router, tools) = orders().merge(reports()).into_parts();
/// ```
pub struct Endpoints<U> {
    router: OpenApiRouter,
    tools: Tools<U>,
}

impl<U: AuthenticatedUser> Endpoints<U> {
    pub fn new(router: OpenApiRouter, tools: Tools<U>) -> Self {
        Self { router, tools }
    }

    /// Routes without MCP tools.
    pub fn from_router(router: OpenApiRouter) -> Self {
        Self::new(router, Tools::new())
    }

    /// Joins the routes, and their OpenAPI, and the tools of both.
    pub fn merge(self, other: Endpoints<U>) -> Self {
        Self {
            router: self.router.merge(other.router),
            tools: self.tools.merge(other.tools),
        }
    }

    pub fn into_parts(self) -> (OpenApiRouter, Tools<U>) {
        (self.router, self.tools)
    }

    pub fn into_router(self) -> OpenApiRouter {
        self.router
    }

    pub fn into_tools(self) -> Tools<U> {
        self.tools
    }
}
