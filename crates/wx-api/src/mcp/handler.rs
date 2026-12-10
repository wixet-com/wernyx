//! Implementation of `rmcp::ServerHandler`: tools only, without resources, prompts or
//! server-to-client requests.

use axum::http::request::Parts;
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, Implementation, InitializeResult, ListToolsResult,
        PaginatedRequestParams, ServerCapabilities, ServerConfig,
    },
    service::RequestContext,
};

use super::{authorization::McpUser, tools::Registry};
use crate::auth::AuthenticatedUser;

/// Data the server announces in `initialize` and `server/discover`.
#[derive(Clone)]
pub(crate) struct ServerIdentity {
    pub name: String,
    pub version: String,
    pub instructions: Option<String>,
}

impl Default for ServerIdentity {
    fn default() -> Self {
        Self {
            name: env!("CARGO_PKG_NAME").into(),
            version: env!("CARGO_PKG_VERSION").into(),
            instructions: None,
        }
    }
}

pub(crate) struct Handler<U> {
    registry: Registry<U>,
    info: ServerConfig,
}

impl<U> Clone for Handler<U> {
    fn clone(&self) -> Self {
        Self {
            registry: self.registry.clone(),
            info: self.info.clone(),
        }
    }
}

impl<U: AuthenticatedUser> Handler<U> {
    pub fn new(registry: Registry<U>, identity: ServerIdentity) -> Self {
        let info = InitializeResult::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(identity.name, identity.version));
        let info = match identity.instructions {
            Some(instructions) => info.with_instructions(instructions),
            None => info,
        };
        Self { registry, info }
    }
}

impl<U: AuthenticatedUser> ServerHandler for Handler<U> {
    fn get_info(&self) -> ServerConfig {
        self.info.clone()
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(self.registry.definitions()))
    }

    fn get_tool(&self, name: &str) -> Option<rmcp::model::Tool> {
        self.registry.definition(name)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        // Inserted by the authorization; if missing, no tool runs without a user.
        let McpUser { user, can_write } = context
            .extensions
            .get::<Parts>()
            .and_then(|parts| parts.extensions.get::<McpUser<U>>())
            .cloned()
            .ok_or_else(|| ErrorData::internal_error("Request without an authorized user", None))?;
        let arguments = request.arguments.unwrap_or_default();
        match self
            .registry
            .call(&request.name, user, can_write, arguments)
            .await
        {
            Some(result) => Ok(result.into()),
            // Protocol error: the name does not match any announced tool.
            None => Err(ErrorData::invalid_params("Unknown tool", None)),
        }
    }
}
