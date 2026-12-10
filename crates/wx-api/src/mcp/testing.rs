//! Tool tests through the full MCP server (features `mcp` and `test-util`, only in
//! `[dev-dependencies]`).
//!
//! Only the token verification is replaced: the common layers, the authorization, rmcp, input
//! validation and error translation are the production ones.
//!
//! ```
//! # #[derive(Clone, serde::Serialize, schemars::JsonSchema)] struct User { id: uuid::Uuid }
//! # impl wx_api::auth::AuthenticatedUser for User {
//! #     fn id(&self) -> uuid::Uuid { self.id }
//! #     fn email(&self) -> &str { "" }
//! # }
//! use std::sync::Arc;
//! use wx_api::{application::ApplicationError, mcp::{NoInput, Tool, Tools, testing::McpTestClient}};
//!
//! async fn whoami(_: (), user: Arc<User>, _: NoInput) -> Result<User, ApplicationError> {
//!     Ok((*user).clone())
//! }
//!
//! # tokio_test(async {
//! let user = User { id: uuid::Uuid::nil() };
//! let client = McpTestClient::authenticated(
//!     user,
//!     Tools::new().tool(Tool::read_only("whoami", "Authenticated user", (), whoami)),
//! );
//! let output = client.call_tool("whoami", serde_json::json!({})).await;
//! assert!(!output.is_error);
//! assert_eq!(output.content["id"], uuid::Uuid::nil().to_string());
//! # });
//! # fn tokio_test(f: impl std::future::Future<Output = ()>) {
//! #     tokio::runtime::Runtime::new().unwrap().block_on(f)
//! # }
//! ```

use std::sync::Arc;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, Response, StatusCode, header},
};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::{
    McpServer, Tools,
    authorization::{TokenVerifier, VerifiedToken, VerifyFuture},
    config::McpConfig,
    tools::{READ_SCOPE, WRITE_SCOPE},
};
use crate::{
    Application,
    auth::{AuthIdentity, AuthenticatedUser, ResolveFuture, ResolverAdapter},
    http::ApiError,
};

/// Resource URL in tests: requests go to `localhost`.
pub const RESOURCE_URL: &str = "http://localhost/mcp";
/// Token the test client sends and the test verifier accepts, with [`READ_SCOPE`] and
/// [`WRITE_SCOPE`].
pub const TOKEN: &str = "test-token";
/// Token accepted with [`READ_SCOPE`] only: write tools answer `insufficient_scope`.
pub const READ_ONLY_TOKEN: &str = "test-token-read-only";
/// Token accepted but without [`READ_SCOPE`].
pub const TOKEN_WITHOUT_SCOPE: &str = "test-token-without-scope";

/// JSON-RPC client over the composed router, without opening a port.
pub struct McpTestClient {
    router: Router,
}

/// Result of `tools/call`.
#[derive(Debug)]
#[non_exhaustive]
pub struct ToolOutput {
    /// `isError`: the tool failed and `content` is the error (`code`, `message`, `errors`).
    pub is_error: bool,
    /// `structuredContent`: the tool's output or the error.
    pub content: Value,
}

impl McpTestClient {
    /// With [`TOKEN`], all requests are from `user`.
    pub fn authenticated<U: AuthenticatedUser>(user: U, tools: Tools<U>) -> Self {
        Self::with_resolver(Arc::new(Linked(Some(user))), tools)
    }

    /// With [`TOKEN`], the identity is valid but has no local user (`403`).
    pub fn unlinked<U: AuthenticatedUser>(tools: Tools<U>) -> Self {
        Self::with_resolver(Arc::new(Linked::<U>(None)), tools)
    }

    fn with_resolver<U: AuthenticatedUser>(
        resolver: Arc<dyn ResolverAdapter<U>>,
        tools: Tools<U>,
    ) -> Self {
        let server = McpServer::new(
            Arc::new(McpConfig::new(RESOURCE_URL).expect("valid test URL")),
            "https://issuer.test".into(),
            Arc::new(FixedTokens),
            resolver,
            tools,
            &crate::metrics::meter(crate::metrics::METER_NAME),
        )
        .expect("valid tools");
        Self {
            router: Application::new(
                crate::ServiceInfo::new("test", "0"),
                Router::new(),
                Default::default(),
            )
            .with_mcp(server)
            .into_router(),
        }
    }

    /// Definitions from `tools/list`, as the client sees them.
    pub async fn list_tools(&self) -> Vec<Value> {
        let response = self.rpc("tools/list", json!({})).await;
        response["result"]["tools"]
            .as_array()
            .cloned()
            .unwrap_or_else(|| panic!("response without tools: {response}"))
    }

    /// Calls a tool with [`TOKEN`]. A protocol failure (e.g., unknown tool) stops the test.
    pub async fn call_tool(&self, name: &str, arguments: Value) -> ToolOutput {
        let response = self
            .rpc(
                "tools/call",
                json!({ "name": name, "arguments": arguments }),
            )
            .await;
        let result = &response["result"];
        assert!(result.is_object(), "response without result: {response}");
        ToolOutput {
            is_error: result["isError"] == true,
            content: result["structuredContent"].clone(),
        }
    }

    /// Full JSON-RPC response (`result` or `error`) with [`TOKEN`].
    pub async fn rpc(&self, method: &str, params: Value) -> Value {
        let response = self
            .send(request(
                Some(TOKEN),
                json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }),
            ))
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        json_body(response).await
    }

    /// Sends an arbitrary HTTP request, to check the authorization.
    pub async fn send(&self, request: Request<Body>) -> Response<Body> {
        self.router.clone().oneshot(request).await.unwrap()
    }
}

/// `POST /mcp` with the headers of an MCP client and, if given, the token.
pub fn request(token: Option<&str>, body: Value) -> Request<Body> {
    let mut request = Request::post("/mcp")
        .header(header::HOST, "localhost")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-11-25");
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    request.body(Body::from(body.to_string())).unwrap()
}

/// JSON body of a response.
pub async fn json_body(response: Response<Body>) -> Value {
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

struct FixedTokens;

impl TokenVerifier for FixedTokens {
    fn verify<'a>(&'a self, token: &'a str) -> VerifyFuture<'a> {
        let scopes = match token {
            TOKEN => vec![READ_SCOPE.to_owned(), WRITE_SCOPE.to_owned()],
            READ_ONLY_TOKEN => vec![READ_SCOPE.to_owned()],
            TOKEN_WITHOUT_SCOPE => Vec::new(),
            _ => return Box::pin(async { Err(ApiError::Unauthorized) }),
        };
        Box::pin(async move {
            Ok(VerifiedToken {
                identity: AuthIdentity::new("https://issuer.test", "test-subject", None)
                    .expect("test identity"),
                scopes,
            })
        })
    }
}

struct Linked<U>(Option<U>);

impl<U: AuthenticatedUser> ResolverAdapter<U> for Linked<U> {
    fn resolve<'a>(&'a self, _identity: &'a AuthIdentity) -> ResolveFuture<'a, U> {
        let user = self.0.clone();
        Box::pin(async move { Ok(user) })
    }
}
