//! Operations declared once and served through REST and MCP: the OpenAPI document, the HTTP
//! behaviour and the MCP tools come from the same function.

use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tower::ServiceExt;
use utoipa::{IntoParams, ToSchema};
use validator::Validate;
use wernyx::{
    Application,
    application::ApplicationError,
    auth::{AuthService, AuthenticatedUser, testing},
    axum::{
        body::Body,
        extract::FromRef,
        http::{Request, StatusCode, header},
    },
    mcp::{
        Tools,
        testing::{self as mcp_testing, McpTestClient},
    },
    schemars::JsonSchema,
    utoipa_axum::router::OpenApiRouter,
};

#[derive(Clone, Serialize, ToSchema, JsonSchema)]
struct User {
    id: uuid::Uuid,
}

impl AuthenticatedUser for User {
    fn id(&self) -> uuid::Uuid {
        self.id
    }
    fn email(&self) -> &str {
        ""
    }
}

fn ana() -> User {
    User {
        id: uuid::Uuid::from_u128(1),
    }
}

#[derive(Clone, Serialize, ToSchema, JsonSchema)]
struct Item {
    id: uuid::Uuid,
    owner_id: uuid::Uuid,
    name: String,
}

#[derive(Serialize, ToSchema, JsonSchema)]
struct Items {
    items: Vec<Item>,
}

/// The module's use cases: items in memory, owned by a user.
#[derive(Clone, Default)]
struct UseCases {
    items: Arc<Mutex<Vec<Item>>>,
}

impl UseCases {
    async fn search(&self, owner_id: uuid::Uuid, name: Option<String>) -> Items {
        let items = self.items.lock().unwrap();
        Items {
            items: items
                .iter()
                .filter(|item| item.owner_id == owner_id)
                .filter(|item| name.as_ref().is_none_or(|name| item.name.contains(name)))
                .cloned()
                .collect(),
        }
    }

    async fn create(&self, owner_id: uuid::Uuid, name: String) -> Item {
        let item = Item {
            id: uuid::Uuid::from_u128(self.items.lock().unwrap().len() as u128 + 100),
            owner_id,
            name,
        };
        self.items.lock().unwrap().push(item.clone());
        item
    }

    async fn get(&self, owner_id: uuid::Uuid, id: uuid::Uuid) -> Result<Item, ApplicationError> {
        let items = self.items.lock().unwrap();
        items
            .iter()
            .find(|item| item.id == id && item.owner_id == owner_id)
            .cloned()
            .ok_or(ApplicationError::NotFound)
    }

    async fn rename(
        &self,
        owner_id: uuid::Uuid,
        id: uuid::Uuid,
        name: String,
    ) -> Result<Item, ApplicationError> {
        let mut items = self.items.lock().unwrap();
        let item = items
            .iter_mut()
            .find(|item| item.id == id && item.owner_id == owner_id)
            .ok_or(ApplicationError::NotFound)?;
        item.name = name;
        Ok(item.clone())
    }

    async fn delete(&self, owner_id: uuid::Uuid, id: uuid::Uuid) -> Result<(), ApplicationError> {
        let mut items = self.items.lock().unwrap();
        let before = items.len();
        items.retain(|item| !(item.id == id && item.owner_id == owner_id));
        if items.len() == before {
            return Err(ApplicationError::NotFound);
        }
        Ok(())
    }
}

mod search_items {
    use super::*;

    #[derive(Debug, Deserialize, IntoParams, JsonSchema, Validate)]
    #[into_params(parameter_in = Query)]
    #[serde(deny_unknown_fields)]
    pub struct Search {
        /// Part of the name.
        #[validate(length(min = 2, max = 50))]
        pub name: Option<String>,
    }

    /// Searches the user's items by name.
    ///
    /// Returns every item when `name` is missing.
    #[wernyx_resource::operation(http(get = "/items", tag = "Items"), mcp)]
    pub async fn search_items(
        use_cases: UseCases,
        user: Arc<User>,
        search: Search,
    ) -> Result<Items, ApplicationError> {
        Ok(use_cases.search(user.id, search.name).await)
    }
}

mod create_item {
    use super::*;

    #[derive(Debug, Deserialize, ToSchema, JsonSchema, Validate)]
    #[serde(deny_unknown_fields)]
    pub struct NewItem {
        #[validate(length(min = 1, max = 50))]
        pub name: String,
    }

    /// Creates an item owned by the user.
    #[wernyx_resource::operation(
        http(post = "/items", tag = "Items", response = "Item created"),
        mcp(additive, title = "Create item")
    )]
    pub async fn create_item(
        use_cases: UseCases,
        user: Arc<User>,
        item: NewItem,
    ) -> Result<Item, ApplicationError> {
        Ok(use_cases.create(user.id, item.name).await)
    }
}

mod delete_item {
    use super::*;

    /// Deletes one of the user's items by id.
    #[wernyx_resource::operation(
        http(delete = "/items/{id}", tag = "Items", not_found = "Item not found"),
        mcp
    )]
    pub async fn delete_item(
        use_cases: UseCases,
        user: Arc<User>,
        id: uuid::Uuid,
    ) -> Result<(), ApplicationError> {
        use_cases.delete(user.id, id).await
    }
}

mod get_item {
    use super::*;

    /// Returns one of the user's items by id.
    #[wernyx_resource::operation(
        http(get = "/items/{id}", tag = "Items", not_found = "Item not found"),
        mcp
    )]
    pub async fn get_item(
        use_cases: UseCases,
        user: Arc<User>,
        id: uuid::Uuid,
    ) -> Result<Item, ApplicationError> {
        use_cases.get(user.id, id).await
    }
}

mod rename_item {
    use super::*;

    #[derive(Debug, Deserialize, ToSchema, JsonSchema, Validate)]
    #[serde(deny_unknown_fields)]
    pub struct Rename {
        #[validate(length(min = 1, max = 50))]
        pub name: String,
    }

    /// Renames one of the user's items.
    #[wernyx_resource::operation(
        http(patch = "/items/{id}", tag = "Items", not_found = "Item not found"),
        mcp(idempotent)
    )]
    pub async fn rename_item(
        use_cases: UseCases,
        user: Arc<User>,
        id: uuid::Uuid,
        changes: Rename,
    ) -> Result<Item, ApplicationError> {
        use_cases.rename(user.id, id, changes.name).await
    }
}

mod me {
    use super::*;

    /// Returns the authenticated user.
    #[wernyx_resource::operation(http(get = "/me"), mcp(name = "whoami"))]
    pub async fn me(_: UseCases, user: Arc<User>) -> Result<User, ApplicationError> {
        Ok((*user).clone())
    }
}

mod clear_items {
    use super::*;

    /// Deletes every item of the user. Only through REST: an agent must not do it.
    #[wernyx_resource::operation(http(delete = "/items"))]
    pub async fn clear_items(use_cases: UseCases, user: Arc<User>) -> Result<(), ApplicationError> {
        use_cases
            .items
            .lock()
            .unwrap()
            .retain(|item| item.owner_id != user.id);
        Ok(())
    }
}

#[derive(Clone)]
struct State {
    use_cases: UseCases,
    auth: AuthService<User>,
}

impl FromRef<State> for UseCases {
    fn from_ref(state: &State) -> Self {
        state.use_cases.clone()
    }
}

impl FromRef<State> for AuthService<User> {
    fn from_ref(state: &State) -> Self {
        state.auth.clone()
    }
}

fn router(use_cases: UseCases, auth: AuthService<User>) -> wernyx::axum::Router {
    let router = OpenApiRouter::new()
        .routes(wernyx::routes!(
            search_items::handler,
            create_item::handler,
            clear_items::handler
        ))
        .routes(wernyx::routes!(
            get_item::handler,
            rename_item::handler,
            delete_item::handler
        ))
        .routes(wernyx::routes!(me::handler))
        .with_state(State { use_cases, auth });
    Application::from_router(wernyx::service_info!(), router).into_router()
}

fn tools(use_cases: UseCases) -> Tools<User> {
    Tools::new()
        .tool(search_items::tool(use_cases.clone()))
        .tool(create_item::tool(use_cases.clone()))
        .tool(get_item::tool(use_cases.clone()))
        .tool(rename_item::tool(use_cases.clone()))
        .tool(delete_item::tool(use_cases.clone()))
        .tool(me::tool(use_cases))
}

async fn send(
    router: &wernyx::axum::Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder().method(method).uri(uri);
    if body.is_some() {
        request = request.header(header::CONTENT_TYPE, "application/json");
    }
    let body = body.map_or_else(Body::empty, |body| Body::from(body.to_string()));
    let response = router
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = wernyx::axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn the_openapi_operation_comes_from_the_function() {
    let router = router(UseCases::default(), testing::anonymous());
    let (_, document) = send(&router, "GET", "/openapi.json", None).await;
    let operation = |path: &str, method: &str| document["paths"][path][method].clone();

    let search = operation("/items", "get");
    assert_eq!(search["operationId"], "search_items");
    assert_eq!(search["summary"], "Searches the user's items by name.");
    assert_eq!(
        search["description"],
        "Returns every item when `name` is missing."
    );
    assert_eq!(search["tags"], json!(["Items"]));
    assert_eq!(search["security"], json!([{ "bearerAuth": [] }]));
    assert_eq!(search["parameters"][0]["name"], "name");
    assert_eq!(search["parameters"][0]["in"], "query");
    assert_eq!(
        search["responses"]["200"]["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/Items"
    );
    // The core's responses are inferred as for any handler.
    for status in ["400", "401", "403", "422", "500", "503"] {
        assert!(search["responses"][status].is_object(), "{status}");
    }

    let create = operation("/items", "post");
    assert_eq!(create["operationId"], "create_item");
    assert_eq!(create["responses"]["201"]["description"], "Item created");
    assert_eq!(
        create["requestBody"]["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/NewItem"
    );

    let delete = operation("/items/{id}", "delete");
    assert_eq!(delete["operationId"], "delete_item");
    assert_eq!(delete["parameters"][0]["in"], "path");
    assert_eq!(delete["responses"]["204"]["description"], "No content");
    assert!(delete["responses"]["204"]["content"].is_null());
    assert_eq!(delete["responses"]["404"]["description"], "Item not found");
    assert_eq!(
        delete["responses"]["404"]["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/ApiErrorResponse_not_found"
    );

    // Path parameters are the arguments named after the route; the body is the other input.
    let get = operation("/items/{id}", "get");
    assert_eq!(get["operationId"], "get_item");
    assert_eq!(
        get["parameters"],
        json!([{
            "name": "id", "in": "path", "required": true,
            "schema": { "type": "string", "format": "uuid" },
        }])
    );
    let rename = operation("/items/{id}", "patch");
    assert_eq!(rename["operationId"], "rename_item");
    assert_eq!(rename["parameters"], get["parameters"]);
    assert_eq!(
        rename["requestBody"]["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/Rename"
    );
    assert_eq!(rename["responses"]["200"]["description"], "OK");
    assert_eq!(rename["responses"]["404"]["description"], "Item not found");

    assert_eq!(operation("/me", "get")["operationId"], "me");
    assert_eq!(operation("/items", "delete")["operationId"], "clear_items");
}

#[tokio::test]
async fn the_rest_operation_runs_the_function_with_the_token_user() {
    let use_cases = UseCases::default();
    let anonymous = router(use_cases.clone(), testing::anonymous());
    assert_eq!(
        send(&anonymous, "GET", "/items", None).await.0,
        StatusCode::UNAUTHORIZED
    );

    let router = router(use_cases, testing::authenticated(ana()));
    let (status, created) = send(&router, "POST", "/items", Some(json!({ "name": "Lamp" }))).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["owner_id"], json!(ana().id));

    let (status, found) = send(&router, "GET", "/items?name=La", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(found["items"][0]["name"], "Lamp");
    let (status, error) = send(&router, "GET", "/items?owner_id=x", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "invalid_query");
    let (status, error) = send(&router, "GET", "/items?name=L", None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(error["errors"]["name"].is_array());

    let uri = format!("/items/{}", created["id"].as_str().unwrap());
    let (status, found) = send(&router, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(found["name"], "Lamp");
    let (status, error) = send(&router, "GET", "/items/not-a-uuid", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "invalid_path");

    let (status, renamed) =
        send(&router, "PATCH", &uri, Some(json!({ "name": "Desk lamp" }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(renamed["name"], "Desk lamp");
    let (status, error) = send(&router, "PATCH", &uri, Some(json!({ "name": "" }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(error["errors"]["name"].is_array());
    let (status, _) = send(
        &router,
        "PATCH",
        &uri,
        Some(json!({ "name": "x", "id": uri })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let (status, _) = send(&router, "DELETE", &uri, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, error) = send(&router, "DELETE", &uri, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "not_found");

    let (status, me) = send(&router, "GET", "/me", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["id"], json!(ana().id));
}

#[tokio::test]
async fn the_mcp_tool_is_the_same_operation() {
    let client = McpTestClient::authenticated(ana(), tools(UseCases::default()));
    let listed = client.list_tools().await;
    let tool = |name: &str| {
        listed
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap_or_else(|| panic!("{name} is not listed"))
            .clone()
    };

    let search = tool("search_items");
    assert_eq!(
        search["description"],
        "Searches the user's items by name.\n\nReturns every item when `name` is missing."
    );
    assert_eq!(search["annotations"]["readOnlyHint"], true);
    assert_eq!(search["inputSchema"]["additionalProperties"], false);
    assert_eq!(search["inputSchema"]["properties"]["name"]["minLength"], 2);

    let create = tool("create_item");
    assert_eq!(create["title"], "Create item");
    assert_eq!(create["annotations"]["readOnlyHint"], false);
    assert_eq!(create["annotations"]["destructiveHint"], false);
    assert_eq!(create["annotations"]["idempotentHint"], false);

    let delete = tool("delete_item");
    assert_eq!(delete["annotations"]["destructiveHint"], true);
    assert_eq!(delete["annotations"]["idempotentHint"], true);
    assert_eq!(delete["inputSchema"]["required"], json!(["id"]));
    assert_eq!(delete["outputSchema"]["type"], "object");

    // Next to path parameters, the input is a field of its own: both levels stay closed.
    let get = tool("get_item");
    assert_eq!(get["annotations"]["readOnlyHint"], true);
    assert_eq!(get["inputSchema"]["required"], json!(["id"]));
    assert_eq!(get["inputSchema"]["additionalProperties"], false);
    let rename = tool("rename_item");
    assert_eq!(rename["annotations"]["destructiveHint"], true);
    assert_eq!(rename["annotations"]["idempotentHint"], true);
    assert_eq!(rename["inputSchema"]["required"], json!(["id", "changes"]));
    assert_eq!(rename["inputSchema"]["additionalProperties"], false);
    assert_eq!(
        rename["inputSchema"]["properties"]["changes"]["$ref"],
        "#/$defs/Rename"
    );
    assert_eq!(
        rename["inputSchema"]["$defs"]["Rename"]["additionalProperties"],
        false
    );

    assert_eq!(tool("whoami")["annotations"]["readOnlyHint"], true);
    assert_eq!(listed.len(), 6, "clear_items has no tool");

    let created = client
        .call_tool("create_item", json!({ "name": "Lamp" }))
        .await;
    assert!(!created.is_error, "{:?}", created.content);
    assert_eq!(created.content["owner_id"], json!(ana().id));
    let found = client
        .call_tool("search_items", json!({ "name": "La" }))
        .await;
    assert_eq!(found.content["items"][0]["name"], "Lamp");
    let invented = client
        .call_tool(
            "create_item",
            json!({ "name": "Lamp", "owner_id": uuid::Uuid::nil() }),
        )
        .await;
    assert_eq!(invented.content["code"], "invalid_arguments");

    let id = created.content["id"].clone();
    let found = client.call_tool("get_item", json!({ "id": id })).await;
    assert_eq!(found.content["name"], "Lamp");
    let renamed = client
        .call_tool(
            "rename_item",
            json!({ "id": id, "changes": { "name": "Desk lamp" } }),
        )
        .await;
    assert!(!renamed.is_error, "{:?}", renamed.content);
    assert_eq!(renamed.content["name"], "Desk lamp");
    let invalid = client
        .call_tool(
            "rename_item",
            json!({ "id": id, "changes": { "name": "" } }),
        )
        .await;
    assert_eq!(invalid.content["code"], "validation_error");
    assert!(
        invalid.content["errors"]["changes.name"].is_array(),
        "{:?}",
        invalid.content
    );
    for invented in [
        json!({ "id": id, "name": "Lamp" }),
        json!({ "id": id, "changes": { "name": "Lamp", "owner_id": id } }),
        json!({ "changes": { "name": "Lamp" } }),
    ] {
        let output = client.call_tool("rename_item", invented).await;
        assert_eq!(output.content["code"], "invalid_arguments");
    }

    let deleted = client.call_tool("delete_item", json!({ "id": id })).await;
    assert!(!deleted.is_error);
    assert_eq!(deleted.content, json!({}));
    let again = client.call_tool("delete_item", json!({ "id": id })).await;
    assert_eq!(again.content["code"], "not_found");

    let whoami = client.call_tool("whoami", json!({})).await;
    assert_eq!(whoami.content["id"], json!(ana().id));
}

#[tokio::test]
async fn write_tools_need_the_write_scope() {
    let client = McpTestClient::authenticated(ana(), tools(UseCases::default()));
    let call = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "create_item", "arguments": { "name": "Lamp" } },
    });
    let response = client
        .send(mcp_testing::request(
            Some(mcp_testing::READ_ONLY_TOKEN),
            call,
        ))
        .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

mod rename_list_item {
    use super::*;

    #[derive(Serialize, ToSchema, JsonSchema)]
    pub struct Renamed {
        pub list_id: uuid::Uuid,
        pub id: uuid::Uuid,
        pub name: String,
    }

    /// Renames an item of one of the user's lists.
    ///
    /// The relation between the list and the item is the function's to check; this one only
    /// returns what it received.
    #[wernyx_resource::operation(
        http(patch = "/lists/{list_id}/items/{id}", tag = "Items"),
        mcp(idempotent)
    )]
    pub async fn rename_list_item(
        _: UseCases,
        _user: Arc<User>,
        id: uuid::Uuid,
        changes: super::rename_item::Rename,
        list_id: uuid::Uuid,
    ) -> Result<Renamed, ApplicationError> {
        Ok(Renamed {
            list_id,
            id,
            name: changes.name,
        })
    }
}

#[tokio::test]
async fn a_route_takes_several_ids_by_name() {
    let list_id = uuid::Uuid::from_u128(7);
    let id = uuid::Uuid::from_u128(8);
    let routes = OpenApiRouter::new()
        .routes(wernyx::routes!(rename_list_item::handler))
        .with_state(State {
            use_cases: UseCases::default(),
            auth: testing::authenticated(ana()),
        });
    let router = Application::from_router(wernyx::service_info!(), routes).into_router();

    // REST: each id reaches the argument named after its segment, whatever their order.
    let uri = format!("/lists/{list_id}/items/{id}");
    let (status, renamed) = send(&router, "PATCH", &uri, Some(json!({ "name": "Lamp" }))).await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    assert_eq!(
        renamed,
        json!({ "list_id": list_id, "id": id, "name": "Lamp" })
    );
    for uri in [
        format!("/lists/not-a-uuid/items/{id}"),
        format!("/lists/{list_id}/items/not-a-uuid"),
    ] {
        let (status, error) = send(&router, "PATCH", &uri, Some(json!({ "name": "Lamp" }))).await;
        assert_eq!(
            (status, error["code"].as_str()),
            (StatusCode::BAD_REQUEST, Some("invalid_path")),
            "{uri}"
        );
    }
    let (_, document) = send(&router, "GET", "/openapi.json", None).await;
    let parameters = &document["paths"]["/lists/{list_id}/items/{id}"]["patch"]["parameters"];
    let mut names: Vec<_> = parameters
        .as_array()
        .unwrap()
        .iter()
        .map(|parameter| {
            assert_eq!(parameter["in"], "path");
            assert_eq!(parameter["required"], true);
            parameter["name"].as_str().unwrap().to_owned()
        })
        .collect();
    names.sort();
    assert_eq!(names, ["id", "list_id"]);

    // MCP: one closed object with both ids and the input under its name.
    let client = McpTestClient::authenticated(
        ana(),
        Tools::new().tool(rename_list_item::tool(UseCases::default())),
    );
    let listed = client.list_tools().await;
    let schema = &listed[0]["inputSchema"];
    let mut required: Vec<_> = schema["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|name| name.as_str().unwrap().to_owned())
        .collect();
    required.sort();
    assert_eq!(required, ["changes", "id", "list_id"]);
    assert_eq!(schema["additionalProperties"], false);
    let renamed = client
        .call_tool(
            "rename_list_item",
            json!({ "list_id": list_id, "id": id, "changes": { "name": "Lamp" } }),
        )
        .await;
    assert!(!renamed.is_error, "{:?}", renamed.content);
    assert_eq!(
        renamed.content,
        json!({ "list_id": list_id, "id": id, "name": "Lamp" })
    );
    let missing = client
        .call_tool(
            "rename_list_item",
            json!({ "id": id, "changes": { "name": "Lamp" } }),
        )
        .await;
    assert_eq!(missing.content["code"], "invalid_arguments");
}
