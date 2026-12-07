//! Full MCP server: authorization, protocol, input and errors. Each test tries to access
//! without permission or with data that does not belong.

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

/// The owner always comes from the user, even if the input carries another.
async fn search(_: (), user: Arc<User>, input: Search) -> Result<Owner, ApplicationError> {
    match input.name.as_str() {
        "missing" => Err(ApplicationError::NotFound),
        "conflict" => Err(ApplicationError::Conflict {
            code: "name_taken",
            message: "The name already exists",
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
        .tool(Tool::read_only("whoami", "Authenticated user", (), whoami).title("Who am I"))
        .tool(Tool::read_only("search", "Searches by name", (), search))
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
    // Also the tool call and the methods other than POST.
    let call = testing::request(None, rpc("tools/call", json!({ "name": "whoami" })));
    assert_eq!(client.send(call).await.status(), StatusCode::UNAUTHORIZED);
    let get = Request::get("/mcp")
        .header(header::HOST, "localhost")
        .body(Body::empty())
        .unwrap();
    assert_eq!(client.send(get).await.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn responses_with_user_data_and_errors_are_not_stored() {
    let client = McpTestClient::authenticated(ana(), tools());
    for (token, status) in [
        (Some(testing::TOKEN), StatusCode::OK),
        (None, StatusCode::UNAUTHORIZED),
    ] {
        let response = client.send(list_request(token)).await;
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    }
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
    assert_eq!(
        testing::json_body(response).await["code"],
        "account_not_linked"
    );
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

    // Without CORS_ALLOWED_ORIGINS, no browser can call, even with a token.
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
    assert_eq!(whoami["title"], "Who am I");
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
    let output = client.call_tool("search", json!({ "name": "lamp" })).await;
    assert_eq!(output.content["owner_id"], json!(ana().id));
}

#[tokio::test]
async fn arguments_cannot_choose_the_owner_or_carry_unknown_fields() {
    let client = McpTestClient::authenticated(ana(), tools());
    let other = uuid::Uuid::from_u128(2);
    for arguments in [
        json!({ "name": "lamp", "owner_id": other }),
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

/// In 2026-07-28 there is no `initialize` or session: each request carries version and
/// capabilities.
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

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
enum ItemSort {
    #[default]
    Id,
    Name,
}

#[derive(Deserialize, JsonSchema, Validate)]
#[serde(deny_unknown_fields)]
struct ItemFilters {
    #[validate(length(min = 3, max = 50))]
    name: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct Echo {
    limit: u16,
    sort: ItemSort,
    name: Option<String>,
}

/// A listing tool takes the same `ListQuery` as the REST operation.
async fn list_items(
    _: (),
    _: Arc<User>,
    query: wx_api::pagination::ListQuery<ItemSort, ItemFilters>,
) -> Result<Echo, ApplicationError> {
    Ok(Echo {
        limit: query.page.limit,
        sort: query.page.sort,
        name: query.filters.name,
    })
}

#[tokio::test]
async fn listing_tools_take_the_rest_list_query() {
    let client = McpTestClient::authenticated(
        ana(),
        Tools::new().tool(Tool::read_only("list_items", "Lists items", (), list_items)),
    );
    let tools = client.list_tools().await;
    let input = &tools[0]["inputSchema"];
    assert_eq!(input["properties"]["limit"]["maximum"], 100);
    assert_eq!(input["properties"]["name"]["minLength"], 3);
    assert_eq!(input["additionalProperties"], false);

    let output = client.call_tool("list_items", json!({})).await;
    assert!(!output.is_error);
    assert_eq!(
        output.content,
        json!({ "limit": 20, "sort": "id", "name": null })
    );
    let output = client
        .call_tool(
            "list_items",
            json!({ "limit": 5, "sort": "name", "name": "abc" }),
        )
        .await;
    assert_eq!(
        output.content,
        json!({ "limit": 5, "sort": "name", "name": "abc" })
    );

    let output = client
        .call_tool("list_items", json!({ "limit": 0, "name": "ab" }))
        .await;
    assert_eq!(output.content["code"], "validation_error");
    assert!(output.content["errors"]["limit"].is_array());
    assert!(output.content["errors"]["name"].is_array());
    let output = client
        .call_tool("list_items", json!({ "owner_id": "x" }))
        .await;
    assert_eq!(output.content["code"], "invalid_arguments");
}

#[derive(Deserialize, JsonSchema, Validate)]
#[serde(deny_unknown_fields)]
struct Rename {
    #[validate(length(min = 3, max = 50))]
    name: String,
}

/// Write tool: the owner is still the token's user.
async fn rename(_: (), user: Arc<User>, input: Rename) -> Result<Owner, ApplicationError> {
    Ok(Owner {
        owner_id: user.id,
        name: input.name,
    })
}

fn writing_tools() -> Tools<User> {
    tools().tool(
        Tool::write("rename", "Renames the user's profile", (), rename)
            .idempotent()
            .title("Rename"),
    )
}

#[tokio::test]
async fn servers_with_write_tools_request_and_announce_the_write_scope() {
    let client = McpTestClient::authenticated(ana(), writing_tools());
    let response = client.send(list_request(None)).await;
    assert_eq!(
        challenge(&response),
        format!("Bearer resource_metadata=\"{METADATA}\", scope=\"mcp:read mcp:write\"")
    );
    let response = client
        .send(
            Request::get("/.well-known/oauth-protected-resource/mcp")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(
        testing::json_body(response).await["scopes_supported"],
        json!(["mcp:read", "mcp:write"])
    );
    // `mcp:write` alone gives no access: reading is the base of every token.
    let response = client
        .send(list_request(Some(testing::TOKEN_WITHOUT_SCOPE)))
        .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn write_tools_are_annotated_and_run_with_the_write_scope() {
    let client = McpTestClient::authenticated(ana(), writing_tools());
    let tools = client.list_tools().await;
    let rename = tools.iter().find(|tool| tool["name"] == "rename").unwrap();
    assert_eq!(rename["title"], "Rename");
    assert_eq!(rename["annotations"]["readOnlyHint"], false);
    assert_eq!(rename["annotations"]["destructiveHint"], true);
    assert_eq!(rename["annotations"]["idempotentHint"], true);

    let output = client.call_tool("rename", json!({ "name": "Ana" })).await;
    assert!(!output.is_error);
    assert_eq!(
        output.content,
        json!({ "owner_id": ana().id, "name": "Ana" })
    );
    let output = client
        .call_tool(
            "rename",
            json!({ "name": "Ana", "owner_id": uuid::Uuid::nil() }),
        )
        .await;
    assert_eq!(output.content["code"], "invalid_arguments");
}

#[tokio::test]
async fn read_only_tokens_get_a_step_up_challenge_for_write_tools() {
    let client = McpTestClient::authenticated(ana(), writing_tools());
    let read_only = |body| testing::request(Some(testing::READ_ONLY_TOKEN), body);

    // Reading keeps working, and the write tools are listed so the agent knows they exist.
    let response = client.send(read_only(rpc("tools/list", json!({})))).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        testing::json_body(response).await["result"]["tools"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let call = rpc("tools/call", json!({ "name": "whoami", "arguments": {} }));
    let response = client.send(read_only(call)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        testing::json_body(response).await["result"]["isError"],
        false
    );

    let call = rpc(
        "tools/call",
        json!({ "name": "rename", "arguments": { "name": "Ana" } }),
    );
    let response = client.send(read_only(call)).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        challenge(&response),
        format!(
            "Bearer error=\"insufficient_scope\", scope=\"mcp:read mcp:write\", resource_metadata=\"{METADATA}\""
        )
    );
    assert_eq!(
        testing::json_body(response).await["code"],
        "insufficient_scope"
    );
}
