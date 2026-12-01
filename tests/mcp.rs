//! Servidor MCP completo: autorización, protocolo, entrada y errores. Cada prueba intenta
//! acceder sin permiso o con datos que no corresponden.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use wx_api::{
    application::ApplicationError,
    auth::AuthenticatedUser,
    axum::{
        body::Body,
        http::{Request, StatusCode, header},
    },
    mcp::{
        NoInput, Tool, Tools,
        testing::{self, McpTestClient},
    },
    schemars::JsonSchema,
    validator::Validate,
};

#[derive(Clone, Serialize, JsonSchema)]
struct User {
    id: uuid::Uuid,
    email: String,
}

impl AuthenticatedUser for User {
    fn id(&self) -> uuid::Uuid {
        self.id
    }
    fn email(&self) -> &str {
        &self.email
    }
}

fn ana() -> User {
    User {
        id: uuid::Uuid::from_u128(1),
        email: "ana@example.com".into(),
    }
}

#[derive(Serialize, JsonSchema)]
struct Owner {
    owner_id: uuid::Uuid,
    name: String,
}

#[derive(Deserialize, JsonSchema, Validate)]
#[serde(deny_unknown_fields)]
struct Search {
    #[validate(length(min = 3, max = 50))]
    name: String,
}

async fn whoami(_: (), user: Arc<User>, _: NoInput) -> Result<User, ApplicationError> {
    Ok((*user).clone())
}

/// El propietario sale siempre del usuario, aunque la entrada traiga otro.
async fn search(_: (), user: Arc<User>, input: Search) -> Result<Owner, ApplicationError> {
    match input.name.as_str() {
        "missing" => Err(ApplicationError::NotFound),
        "conflict" => Err(ApplicationError::Conflict {
            code: "name_taken",
            message: "El nombre ya existe",
        }),
        "broken" => Err(ApplicationError::Internal(wx_api::anyhow::anyhow!(
            "detalle interno secreto"
        ))),
        _ => Ok(Owner {
            owner_id: user.id,
            name: input.name,
        }),
    }
}

fn tools() -> Tools<User> {
    Tools::new()
        .tool(Tool::read_only("whoami", "Usuario autenticado", (), whoami).title("Quién soy"))
        .tool(Tool::read_only("search", "Busca por nombre", (), search))
}

fn rpc(method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })
}

fn list_request(token: Option<&str>) -> Request<Body> {
    testing::request(token, rpc("tools/list", json!({})))
}

fn challenge(response: &wx_api::axum::http::Response<Body>) -> String {
    response.headers()[header::WWW_AUTHENTICATE]
        .to_str()
        .unwrap()
        .to_owned()
}

const METADATA: &str = "http://localhost/.well-known/oauth-protected-resource/mcp";

#[tokio::test]
async fn anonymous_requests_get_the_oauth_challenge() {
    let client = McpTestClient::authenticated(ana(), tools());
    let response = client.send(list_request(None)).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        challenge(&response),
        format!("Bearer resource_metadata=\"{METADATA}\", scope=\"mcp:read\"")
    );
    // También la llamada a una tool y los métodos que no son POST.
    let call = testing::request(None, rpc("tools/call", json!({ "name": "whoami" })));
    assert_eq!(client.send(call).await.status(), StatusCode::UNAUTHORIZED);
    let get = Request::get("/mcp")
        .header(header::HOST, "localhost")
        .body(Body::empty())
        .unwrap();
    assert_eq!(client.send(get).await.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn invalid_tokens_are_rejected_without_details() {
    let client = McpTestClient::authenticated(ana(), tools());
    for token in ["forged", ""] {
        let response = client.send(list_request(Some(token))).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{token:?}");
        assert!(challenge(&response).starts_with("Bearer error=\"invalid_token\""));
        let body = testing::json_body(response).await;
        assert_eq!(body["code"], "unauthorized");
    }
}

#[tokio::test]
async fn tokens_without_the_scope_get_insufficient_scope() {
    let client = McpTestClient::authenticated(ana(), tools());
    let response = client
        .send(list_request(Some(testing::TOKEN_WITHOUT_SCOPE)))
        .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        challenge(&response),
        format!(
            "Bearer error=\"insufficient_scope\", scope=\"mcp:read\", resource_metadata=\"{METADATA}\""
        )
    );
    assert_eq!(
        testing::json_body(response).await["code"],
        "insufficient_scope"
    );
}

#[tokio::test]
async fn identities_without_a_local_user_are_forbidden() {
    let client = McpTestClient::unlinked(tools());
    let response = client.send(list_request(Some(testing::TOKEN))).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(testing::json_body(response).await["code"], "forbidden");
}

#[tokio::test]
async fn other_hosts_and_browser_origins_are_rejected_before_the_token() {
    let client = McpTestClient::authenticated(ana(), tools());
    let mut wrong_host = list_request(Some(testing::TOKEN));
    wrong_host
        .headers_mut()
        .insert(header::HOST, "evil.example".parse().unwrap());
    let response = client.send(wrong_host).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        testing::json_body(response).await["code"],
        "host_not_allowed"
    );

    // Sin CORS_ALLOWED_ORIGINS, ningún navegador puede llamar, aunque tenga token.
    let mut browser = list_request(Some(testing::TOKEN));
    browser
        .headers_mut()
        .insert(header::ORIGIN, "https://evil.example".parse().unwrap());
    let response = client.send(browser).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        testing::json_body(response).await["code"],
        "origin_not_allowed"
    );
}

#[tokio::test]
async fn protected_resource_metadata_is_public() {
    let client = McpTestClient::authenticated(ana(), tools());
    for path in [
        "/.well-known/oauth-protected-resource/mcp",
        "/.well-known/oauth-protected-resource",
    ] {
        let response = client
            .send(Request::get(path).body(Body::empty()).unwrap())
            .await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(
            testing::json_body(response).await,
            json!({
                "resource": testing::RESOURCE_URL,
                "authorization_servers": ["https://issuer.test"],
                "scopes_supported": ["mcp:read"],
                "bearer_methods_supported": ["header"],
            })
        );
    }
}

#[tokio::test]
async fn initialize_and_tools_list_describe_read_only_tools() {
    let client = McpTestClient::authenticated(ana(), tools());
    let initialize = client
        .rpc(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": { "name": "test", "version": "1" },
            }),
        )
        .await;
    assert_eq!(initialize["result"]["protocolVersion"], "2025-11-25");
    assert!(initialize["result"]["capabilities"]["tools"].is_object());

    let tools = client.list_tools().await;
    let names: Vec<_> = tools.iter().map(|tool| tool["name"].clone()).collect();
    assert_eq!(names, ["whoami", "search"]);
    let whoami = &tools[0];
    assert_eq!(whoami["title"], "Quién soy");
    assert_eq!(whoami["annotations"]["readOnlyHint"], true);
    assert_eq!(whoami["annotations"]["destructiveHint"], false);
    assert_eq!(whoami["inputSchema"]["additionalProperties"], false);
    assert_eq!(whoami["outputSchema"]["type"], "object");
    assert_eq!(tools[1]["inputSchema"]["required"], json!(["name"]));
}

#[tokio::test]
async fn tools_receive_the_user_of_the_token() {
    let client = McpTestClient::authenticated(ana(), tools());
    let output = client.call_tool("whoami", json!({})).await;
    assert!(!output.is_error);
    assert_eq!(
        output.content,
        json!({ "id": ana().id, "email": "ana@example.com" })
    );
    let output = client
        .call_tool("search", json!({ "name": "lámpara" }))
        .await;
    assert_eq!(output.content["owner_id"], json!(ana().id));
}

#[tokio::test]
async fn arguments_cannot_choose_the_owner_or_carry_unknown_fields() {
    let client = McpTestClient::authenticated(ana(), tools());
    let other = uuid::Uuid::from_u128(2);
    for arguments in [
        json!({ "name": "lámpara", "owner_id": other }),
        json!({ "owner_id": other }),
        json!({ "name": 42 }),
    ] {
        let output = client.call_tool("search", arguments.clone()).await;
        assert!(output.is_error, "{arguments}");
        assert_eq!(output.content["code"], "invalid_arguments");
        assert!(!output.content.to_string().contains(&other.to_string()));
    }
    let output = client
        .call_tool("whoami", json!({ "user_id": other }))
        .await;
    assert!(output.is_error);
    assert_eq!(output.content["code"], "invalid_arguments");
}

#[tokio::test]
async fn validation_errors_list_fields_without_received_values() {
    let client = McpTestClient::authenticated(ana(), tools());
    let output = client.call_tool("search", json!({ "name": "zq" })).await;
    assert!(output.is_error);
    assert_eq!(output.content["code"], "validation_error");
    assert_eq!(output.content["errors"]["name"][0]["code"], "length");
    assert!(!output.content.to_string().contains("zq"));
}

#[tokio::test]
async fn application_errors_use_the_api_codes_and_hide_internal_details() {
    let client = McpTestClient::authenticated(ana(), tools());
    for (name, code) in [
        ("missing", "not_found"),
        ("conflict", "name_taken"),
        ("broken", "internal_error"),
    ] {
        let output = client.call_tool("search", json!({ "name": name })).await;
        assert!(output.is_error, "{name}");
        assert_eq!(output.content["code"], code, "{name}");
        assert!(!output.content.to_string().contains("secreto"));
    }
}

#[tokio::test]
async fn unknown_tools_are_protocol_errors() {
    let client = McpTestClient::authenticated(ana(), tools());
    let response = client
        .rpc("tools/call", json!({ "name": "delete_everything" }))
        .await;
    assert_eq!(response["error"]["code"], -32602);
    assert!(response.get("result").is_none());
}

/// En 2026-07-28 no hay `initialize` ni sesión: cada petición lleva versión y capacidades.
#[tokio::test]
async fn stateless_protocol_works_without_initialize() {
    let client = McpTestClient::authenticated(ana(), tools());
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
    });
    let send = |method: &'static str, name: Option<&'static str>, params: Value| {
        let mut request = testing::request(Some(testing::TOKEN), rpc(method, params));
        let headers = request.headers_mut();
        headers.insert("mcp-protocol-version", "2026-07-28".parse().unwrap());
        headers.insert("mcp-method", method.parse().unwrap());
        if let Some(name) = name {
            headers.insert("mcp-name", name.parse().unwrap());
        }
        request
    };
    let discover = client
        .send(send("server/discover", None, json!({ "_meta": meta })))
        .await;
    assert_eq!(discover.status(), StatusCode::OK);
    let discover = testing::json_body(discover).await;
    assert!(
        discover["result"]["supportedVersions"]
            .as_array()
            .unwrap()
            .contains(&json!("2026-07-28"))
    );
    let call = client
        .send(send(
            "tools/call",
            Some("whoami"),
            json!({ "name": "whoami", "arguments": {}, "_meta": meta }),
        ))
        .await;
    assert_eq!(call.status(), StatusCode::OK);
    let call = testing::json_body(call).await;
    assert_eq!(call["result"]["structuredContent"]["id"], json!(ana().id));
}
