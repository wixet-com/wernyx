//! Pruebas de tools a través del servidor MCP completo (features `mcp` y `test-util`, solo
//! en `[dev-dependencies]`).
//!
//! Solo se sustituye la verificación del token: las capas comunes, la autorización, rmcp, la
//! validación de la entrada y la traducción de errores son las de producción.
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
//!     Tools::new().tool(Tool::read_only("whoami", "Usuario autenticado", (), whoami)),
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
    tools::READ_SCOPE,
};
use crate::{
    Application,
    auth::{AuthIdentity, AuthenticatedUser, ResolveFuture, ResolverAdapter},
    http::ApiError,
};

/// URL del recurso en las pruebas: las peticiones van a `localhost`.
pub const RESOURCE_URL: &str = "http://localhost/mcp";
/// Token que el cliente de prueba envía y el verificador de prueba acepta.
pub const TOKEN: &str = "test-token";
/// Token aceptado pero sin [`READ_SCOPE`].
pub const TOKEN_WITHOUT_SCOPE: &str = "test-token-without-scope";

/// Cliente JSON-RPC sobre el router compuesto, sin abrir un puerto.
pub struct McpTestClient {
    router: Router,
}

/// Resultado de `tools/call`.
#[derive(Debug)]
#[non_exhaustive]
pub struct ToolOutput {
    /// `isError`: la tool falló y `content` es el error (`code`, `message`, `errors`).
    pub is_error: bool,
    /// `structuredContent`: la salida de la tool o el error.
    pub content: Value,
}

impl McpTestClient {
    /// Con [`TOKEN`], todas las peticiones son de `user`.
    pub fn authenticated<U: AuthenticatedUser>(user: U, tools: Tools<U>) -> Self {
        Self::with_resolver(Arc::new(Linked(Some(user))), tools)
    }

    /// Con [`TOKEN`], la identidad es válida pero no tiene usuario local (`403`).
    pub fn unlinked<U: AuthenticatedUser>(tools: Tools<U>) -> Self {
        Self::with_resolver(Arc::new(Linked::<U>(None)), tools)
    }

    fn with_resolver<U: AuthenticatedUser>(
        resolver: Arc<dyn ResolverAdapter<U>>,
        tools: Tools<U>,
    ) -> Self {
        let server = McpServer::new(
            Arc::new(McpConfig::new(RESOURCE_URL).expect("URL de prueba válida")),
            "https://issuer.test".into(),
            Arc::new(FixedTokens),
            resolver,
            tools,
            &crate::metrics::meter(crate::metrics::METER_NAME),
        )
        .expect("tools válidas");
        Self {
            router: Application::new(Router::new(), Default::default())
                .with_mcp(server)
                .into_router(),
        }
    }

    /// Definiciones de `tools/list`, tal como las ve el cliente.
    pub async fn list_tools(&self) -> Vec<Value> {
        let response = self.rpc("tools/list", json!({})).await;
        response["result"]["tools"]
            .as_array()
            .cloned()
            .unwrap_or_else(|| panic!("respuesta sin tools: {response}"))
    }

    /// Llama a una tool con [`TOKEN`]. Un fallo de protocolo (p. ej., tool desconocida)
    /// detiene la prueba.
    pub async fn call_tool(&self, name: &str, arguments: Value) -> ToolOutput {
        let response = self
            .rpc(
                "tools/call",
                json!({ "name": name, "arguments": arguments }),
            )
            .await;
        let result = &response["result"];
        assert!(result.is_object(), "respuesta sin resultado: {response}");
        ToolOutput {
            is_error: result["isError"] == true,
            content: result["structuredContent"].clone(),
        }
    }

    /// Respuesta JSON-RPC completa (`result` o `error`) con [`TOKEN`].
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

    /// Envía una petición HTTP arbitraria, para comprobar la autorización.
    pub async fn send(&self, request: Request<Body>) -> Response<Body> {
        self.router.clone().oneshot(request).await.unwrap()
    }
}

/// `POST /mcp` con las cabeceras de un cliente MCP y, si se indica, el token.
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

/// Cuerpo JSON de una respuesta.
pub async fn json_body(response: Response<Body>) -> Value {
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

struct FixedTokens;

impl TokenVerifier for FixedTokens {
    fn verify<'a>(&'a self, token: &'a str) -> VerifyFuture<'a> {
        let scopes = match token {
            TOKEN => vec![READ_SCOPE.to_owned()],
            TOKEN_WITHOUT_SCOPE => Vec::new(),
            _ => return Box::pin(async { Err(ApiError::Unauthorized) }),
        };
        Box::pin(async move {
            Ok(VerifiedToken {
                identity: AuthIdentity::new("https://issuer.test", "test-subject", None)
                    .expect("identidad de prueba"),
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
