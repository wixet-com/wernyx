//! The contract of a resource owned by the user, checked over REST and MCP (feature
//! `test-util`, only in `[dev-dependencies]`).
//!
//! [`OwnedResource`] runs, against the module's real router and tools with a shared fake
//! repository, the checks every owned resource needs and that were otherwise copied into each
//! module's tests: authentication, isolation between two users, owner and id fields rejected in
//! the input, cursors bound to their owner, and the write scope of the write tools. The
//! operations are found in the router's OpenAPI and the tools in `tools/list`, so a new
//! operation is checked without changing the test. Tests of the module's own rules
//! (validation, normalization, filters, order) stay in the module.

use serde_json::{Map, Value, json};
use tower::ServiceExt;
use wernyx::{
    auth::{AuthService, AuthenticatedUser, testing},
    axum::{
        Router,
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    },
    mcp::{
        Endpoints, Tools,
        testing::{McpTestClient, READ_ONLY_TOKEN, json_body, request},
    },
    utoipa_axum::router::OpenApiRouter,
    uuid::Uuid,
};

/// Fields that would name an owner or choose an id; an owned resource's input rejects them.
const FORGED_FIELDS: [&str; 4] = ["id", "user_id", "owner_id", "owner"];

type EndpointsFactory<U> = Box<dyn Fn(AuthService<U>) -> Endpoints<U>>;

/// The owned-resource contract of one collection, checked with [`check`](Self::check).
///
/// ```ignore
/// #[tokio::test]
/// async fn products_are_an_owned_resource() {
///     let repository = FakeRepository::default();
///     let signer = CursorSigner::from_key([7; 32]);
///     OwnedResource::new("/products", user(USER_A), user(USER_B), move |auth| {
///         router::endpoints(repository.clone(), signer.clone(), auth)
///     })
///     .create(json!({ "name": "Keyboard", "description": "Mechanical" }))
///     .update(json!({ "name": "Keyboard TKL" }))
///     .check()
///     .await;
/// }
/// ```
///
/// | Check | REST | MCP |
/// |---|---|---|
/// | Authentication | every operation that requires a user answers `401` anonymous and `403` unlinked ([`assert_user_required`](wernyx::auth::testing::assert_user_required)) | write tools answer `403` with a read-only token; read tools do not |
/// | Owner and id in the input | `id`, `user_id`, `owner_id`, `owner` in a create or update body: `422`; `owner_id`, `user_id` in the listing's query: `400` | the same fields in the arguments: `invalid_arguments` |
/// | Isolation | the other user gets `404` from get, update and delete, and does not see the item in the listing | the same through the tools (`not_found`) |
/// | Cursor | a cursor of the owner's listing is rejected for the other user (`400`) | — |
/// | Lifecycle | the owner reads what was created, updates it, deletes it, and a second delete is `404` | the same through the tools |
/// | Parent ([`parent`](Self::parent)) | the other user gets `404` listing or creating under the owner's parent, and so does the owner under a missing one; the parent's id in a body: `422`; the owner's cursor is rejected under the other user's parent (`400`) | listing or creating under the owner's parent: `not_found` for the other user |
///
/// The routes are the collection (`/products`: list with `GET`, create with `POST`) and the
/// item below it (`/products/{id}`: `GET`, `PATCH` or `PUT`, `DELETE`); a check runs when its
/// operation exists. The tools are the operations' namesakes (`create_product`), found by the
/// operation id. Both users and the routers share the repository the closures capture.
///
/// A collection nested in a parent (`resource!`'s `parent`) names the parent's parameter in its
/// path, `"/products/{product_id}/variants"`, and gives each user's parent with
/// [`parent`](Self::parent); its items are at the last segment, `/variants/{id}`.
pub struct OwnedResource<U: AuthenticatedUser> {
    collection: String,
    parent: Option<Parent>,
    owner: U,
    other: U,
    endpoints: EndpointsFactory<U>,
    create: Option<Value>,
    update: Option<Value>,
}

/// The parent of a nested collection: the parameter in its path and each user's parent.
struct Parent {
    parameter: String,
    owner: Uuid,
    other: Uuid,
}

/// One operation of the resource, from the OpenAPI.
struct Operation {
    path: String,
    method: &'static str,
    id: String,
}

/// The operations found, by role.
#[derive(Default)]
struct Operations {
    list: Option<Operation>,
    create: Option<Operation>,
    get: Option<Operation>,
    update: Option<Operation>,
    delete: Option<Operation>,
    /// The item path's parameter (`id` in `/products/{id}`).
    parameter: Option<String>,
}

impl<U: AuthenticatedUser> OwnedResource<U> {
    /// `collection` is the collection's path (`/products`); `owner` and `other` are two
    /// different users; `endpoints` builds the module's routes and tools (what its `router.rs`
    /// returns) with the authentication it gets. The tools are checked when there are any.
    pub fn new(
        collection: &str,
        owner: U,
        other: U,
        endpoints: impl Fn(AuthService<U>) -> Endpoints<U> + 'static,
    ) -> Self {
        assert_ne!(owner.id(), other.id(), "the two users must be different");
        Self {
            collection: collection.trim_end_matches('/').to_owned(),
            parent: None,
            owner,
            other,
            endpoints: Box::new(endpoints),
            create: None,
            update: None,
        }
    }

    /// The parents of a nested collection: one of `owner`'s and one of `other`'s, already in
    /// the repository. The collection's path names the parameter:
    /// `"/products/{product_id}/variants"`.
    pub fn parent(mut self, owner: Uuid, other: Uuid) -> Self {
        assert_ne!(owner, other, "each user has their own parent");
        let parameter = self
            .collection
            .split_once('{')
            .and_then(|(_, rest)| rest.split_once('}'))
            .map(|(parameter, _)| parameter.to_owned())
            .unwrap_or_else(|| {
                panic!(
                    "a nested collection names the parent in its path: \
                     `\"/products/{{product_id}}/variants\"`, not `{}`",
                    self.collection
                )
            });
        self.parent = Some(Parent {
            parameter,
            owner,
            other,
        });
        self
    }

    /// The collection under `parent`, or the collection itself when it has no parent.
    fn collection_in(&self, parent: impl Fn(&Parent) -> Uuid) -> String {
        match &self.parent {
            Some(found) => self.collection.replace(
                &format!("{{{}}}", found.parameter),
                &parent(found).to_string(),
            ),
            None => self.collection.clone(),
        }
    }

    /// Where the items are: below the collection, or below its last segment when it is nested.
    fn items(&self) -> String {
        match &self.parent {
            Some(_) => {
                let last = self.collection.rsplit('/').next().unwrap_or_default();
                format!("/{last}")
            }
            None => self.collection.clone(),
        }
    }

    /// The fields a body must not have: the owner, the id and, when nested, the parent.
    fn forged_fields(&self) -> Vec<&str> {
        let mut fields = FORGED_FIELDS.to_vec();
        if let Some(parent) = &self.parent {
            fields.push(&parent.parameter);
        }
        fields
    }

    /// A valid create body (and tool arguments): a JSON object.
    pub fn create(mut self, body: Value) -> Self {
        assert!(body.is_object(), "the create body is a JSON object");
        self.create = Some(body);
        self
    }

    /// A valid update body (the input of the update tool): a JSON object. Required when the
    /// item has `PATCH` or `PUT`.
    pub fn update(mut self, body: Value) -> Self {
        assert!(body.is_object(), "the update body is a JSON object");
        self.update = Some(body);
        self
    }

    /// Runs the checks and returns what was checked (`"REST DELETE /products/{id}: other user
    /// gets 404"`), so the test can assert that an operation was not left out. Panics with the
    /// failing check.
    pub async fn check(self) -> Vec<String> {
        let mut checked = Vec::new();
        if self.parent.is_none() && self.collection.contains('{') {
            panic!(
                "`{}` names a parent: give each user's with `.parent(owner, other)`",
                self.collection
            );
        }
        for operation in testing::assert_user_required(|auth| self.router(auth)).await {
            checked.push(format!("REST {operation}: 401 anonymous, 403 unlinked"));
        }
        let operations = self.operations();
        let create = operations.create.as_ref().unwrap_or_else(|| {
            panic!(
                "no `POST {}`: the contract creates an item to check it",
                self.collection
            )
        });
        let create_body = self.create.clone().unwrap_or_else(|| {
            panic!(
                "`POST {}` exists: give a valid body with `.create(...)`",
                self.collection
            )
        });
        if operations.update.is_some() && self.update.is_none() {
            panic!(
                "`{} {}` exists: give a valid body with `.update(...)`",
                operations.update.as_ref().map_or("", |o| o.method),
                operations.update.as_ref().map_or("", |o| o.path.as_str())
            );
        }
        let http = Http {
            owner: self.client(&self.owner),
            other: self.client(&self.other),
        };
        self.check_rest(&http, &operations, create, &create_body, &mut checked)
            .await;
        if !self.tools().is_empty() {
            let mcp = Mcp {
                owner: McpTestClient::authenticated(self.owner.clone(), self.tools()),
                other: McpTestClient::authenticated(self.other.clone(), self.tools()),
            };
            self.check_tools(&mcp, &operations, &create_body, &mut checked)
                .await;
        }
        checked
    }

    fn router(&self, auth: AuthService<U>) -> OpenApiRouter {
        (self.endpoints)(auth).into_router()
    }

    /// The tools take the user from the token: the authentication only completes the state.
    fn tools(&self) -> Tools<U> {
        (self.endpoints)(testing::anonymous()).into_tools()
    }

    fn client(&self, user: &U) -> Router {
        self.router(testing::authenticated(user.clone()))
            .split_for_parts()
            .0
    }

    fn operations(&self) -> Operations {
        let (_, openapi) = self.router(testing::anonymous()).split_for_parts();
        let document = serde_json::to_value(openapi).expect("OpenAPI serializes");
        let mut operations = Operations::default();
        let item_prefix = format!("{}/{{", self.items());
        for (path, item) in document["paths"].as_object().into_iter().flatten() {
            let is_collection = *path == self.collection;
            let parameter = path
                .strip_prefix(&item_prefix)
                .and_then(|rest| rest.strip_suffix('}'))
                .filter(|name| !name.contains(['/', '{', '}']));
            if !is_collection && parameter.is_none() {
                continue;
            }
            for (method, operation) in item.as_object().into_iter().flatten() {
                let found = |method: &'static str| Operation {
                    path: path.clone(),
                    method,
                    id: operation["operationId"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                };
                match (is_collection, method.as_str()) {
                    (true, "get") => operations.list = Some(found("GET")),
                    (true, "post") => operations.create = Some(found("POST")),
                    (false, "get") => operations.get = Some(found("GET")),
                    (false, "patch") => operations.update = Some(found("PATCH")),
                    (false, "put") if operations.update.is_none() => {
                        operations.update = Some(found("PUT"));
                    }
                    (false, "delete") => operations.delete = Some(found("DELETE")),
                    _ => continue,
                }
                if let Some(parameter) = parameter {
                    operations.parameter = Some(parameter.to_owned());
                }
            }
        }
        operations
    }

    async fn check_rest(
        &self,
        http: &Http,
        operations: &Operations,
        create: &Operation,
        body: &Value,
        checked: &mut Vec<String>,
    ) {
        let label = |operation: &Operation, what: &str| {
            format!("REST {} {}: {what}", operation.method, operation.path)
        };
        let collection = &self.collection_in(|parent| parent.owner);
        // The other user's own collection: the same one when there is no parent.
        let others = &self.collection_in(|parent| parent.other);

        for field in self.forged_fields() {
            let forged = with_field(body, field, json!(self.other.id()));
            let (status, _) = send(&http.owner, "POST", collection, Some(forged)).await;
            assert_eq!(
                status,
                StatusCode::UNPROCESSABLE_ENTITY,
                "POST {collection} with `{field}` in the body must be rejected"
            );
        }
        checked.push(label(create, "rejects id and owner fields (422)"));
        if self.parent.is_some() {
            let (status, _) = send(&http.other, "POST", collection, Some(body.clone())).await;
            assert_eq!(
                status,
                StatusCode::NOT_FOUND,
                "POST {collection} by the other user, under the owner's parent"
            );
            let missing = self.collection_in(|_| Uuid::max());
            let (status, _) = send(&http.owner, "POST", &missing, Some(body.clone())).await;
            assert_eq!(
                status,
                StatusCode::NOT_FOUND,
                "POST {missing}, under a missing parent"
            );
            checked.push(label(
                create,
                "404 under another user's parent or a missing one",
            ));
        }

        let (status, created) = send(&http.owner, "POST", collection, Some(body.clone())).await;
        assert!(
            status.is_success(),
            "POST {collection} with the `.create(...)` body answered {status}: {created}"
        );
        let id = created["id"]
            .as_str()
            .unwrap_or_else(|| panic!("POST {collection} returned no `id`: {created}"))
            .to_owned();
        let item = format!("{}/{id}", self.items());

        if let Some(get) = &operations.get {
            let (status, found) = send(&http.owner, "GET", &item, None).await;
            assert_eq!(status, StatusCode::OK, "GET {item} by its owner: {found}");
            assert_eq!(found, created, "GET {item} returns what POST created");
            let (status, _) = send(&http.other, "GET", &item, None).await;
            assert_eq!(
                status,
                StatusCode::NOT_FOUND,
                "GET {item} by the other user"
            );
            checked.push(label(get, "owner reads it, other user gets 404"));
        }

        if let Some(list) = &operations.list {
            let (status, page) = send(&http.owner, "GET", collection, None).await;
            assert_eq!(
                status,
                StatusCode::OK,
                "GET {collection} by the owner: {page}"
            );
            assert!(
                contains(&page, &id),
                "GET {collection} by the owner lists the item"
            );
            let (status, page) = send(&http.other, "GET", others, None).await;
            assert_eq!(status, StatusCode::OK, "GET {others} by the other user");
            assert!(
                !contains(&page, &id),
                "GET {others} by the other user hides the item"
            );
            if self.parent.is_some() {
                let (status, _) = send(&http.other, "GET", collection, None).await;
                assert_eq!(
                    status,
                    StatusCode::NOT_FOUND,
                    "GET {collection} by the other user, under the owner's parent"
                );
                let missing = self.collection_in(|_| Uuid::max());
                let (status, _) = send(&http.owner, "GET", &missing, None).await;
                assert_eq!(
                    status,
                    StatusCode::NOT_FOUND,
                    "GET {missing}, under a missing parent"
                );
                checked.push(label(
                    list,
                    "404 under another user's parent or a missing one",
                ));
            }
            for field in ["owner_id", "user_id"] {
                let uri = format!("{collection}?{field}={}", self.other.id());
                let (status, _) = send(&http.owner, "GET", &uri, None).await;
                assert_eq!(
                    status,
                    StatusCode::BAD_REQUEST,
                    "GET {uri} must be rejected"
                );
            }
            // A second item gives the first page a cursor.
            let (status, _) = send(&http.owner, "POST", collection, Some(body.clone())).await;
            assert!(status.is_success(), "second POST {collection}: {status}");
            let (_, page) = send(&http.owner, "GET", &format!("{collection}?limit=1"), None).await;
            let cursor = page["next_cursor"].as_str().unwrap_or_else(|| {
                panic!("GET {collection}?limit=1 with two items has no `next_cursor`: {page}")
            });
            let uri = format!("{collection}?limit=1&after={cursor}");
            let (status, _) = send(&http.owner, "GET", &uri, None).await;
            assert_eq!(
                status,
                StatusCode::OK,
                "the owner continues with the cursor"
            );
            let uri = format!("{others}?limit=1&after={cursor}");
            let (status, _) = send(&http.other, "GET", &uri, None).await;
            assert_eq!(
                status,
                StatusCode::BAD_REQUEST,
                "the owner's cursor must be rejected for the other user"
            );
            checked.push(label(
                list,
                "owner-scoped, rejects owner filters (400), cursor bound to the owner",
            ));
        }

        if let (Some(update), Some(changes)) = (&operations.update, &self.update) {
            let method = update.method;
            let (status, _) = send(&http.other, method, &item, Some(changes.clone())).await;
            assert_eq!(
                status,
                StatusCode::NOT_FOUND,
                "{method} {item} by the other user"
            );
            for field in self.forged_fields() {
                let forged = with_field(changes, field, json!(self.other.id()));
                let (status, _) = send(&http.owner, method, &item, Some(forged)).await;
                assert_eq!(
                    status,
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "{method} {item} with `{field}` in the body must be rejected"
                );
            }
            let (status, updated) = send(&http.owner, method, &item, Some(changes.clone())).await;
            assert!(
                status.is_success(),
                "{method} {item} by the owner: {status} {updated}"
            );
            checked.push(label(
                update,
                "other user gets 404, rejects id and owner fields (422), owner updates",
            ));
        }

        if let Some(delete) = &operations.delete {
            let (status, _) = send(&http.other, "DELETE", &item, None).await;
            assert_eq!(
                status,
                StatusCode::NOT_FOUND,
                "DELETE {item} by the other user"
            );
            let (status, _) = send(&http.owner, "DELETE", &item, None).await;
            assert!(status.is_success(), "DELETE {item} by the owner: {status}");
            let (status, _) = send(&http.owner, "DELETE", &item, None).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "a second DELETE {item}");
            if operations.get.is_some() {
                let (status, _) = send(&http.owner, "GET", &item, None).await;
                assert_eq!(status, StatusCode::NOT_FOUND, "GET {item} after DELETE");
            }
            checked.push(label(
                delete,
                "other user gets 404, owner deletes, second delete 404",
            ));
        }
    }

    async fn check_tools(
        &self,
        mcp: &Mcp,
        operations: &Operations,
        create_body: &Value,
        checked: &mut Vec<String>,
    ) {
        let tools = mcp.owner.list_tools().await;
        for tool in &tools {
            let name = tool["name"].as_str().unwrap_or_default();
            let read_only = tool["annotations"]["readOnlyHint"] == true;
            let response = mcp
                .owner
                .send(request(
                    Some(READ_ONLY_TOKEN),
                    json!({
                        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                        "params": { "name": name, "arguments": {} },
                    }),
                ))
                .await;
            let status = response.status();
            if read_only {
                assert_eq!(
                    status,
                    StatusCode::OK,
                    "read tool `{name}` with a read-only token"
                );
                let body = json_body(response).await;
                assert_ne!(
                    body["result"]["structuredContent"]["code"], "insufficient_scope",
                    "read tool `{name}` with a read-only token: {body}"
                );
            } else {
                assert_eq!(
                    status,
                    StatusCode::FORBIDDEN,
                    "write tool `{name}` with a read-only token"
                );
            }
            checked.push(format!(
                "MCP {name}: {}",
                if read_only {
                    "works with mcp:read"
                } else {
                    "needs mcp:write"
                }
            ));
        }
        let tool = |operation: &Option<Operation>| {
            operation
                .as_ref()
                .map(|operation| operation.id.clone())
                .filter(|id| tools.iter().any(|tool| tool["name"] == id.as_str()))
        };
        let parameter = operations.parameter.clone().unwrap_or_else(|| "id".into());
        // A nested collection's tools take the parent's id next to their input:
        // `{"product_id": …, "variant": {…}}`.
        let in_parent = |name: &str, parent: Uuid, input: Value| match &self.parent {
            Some(found) => {
                let mut arguments = Map::new();
                arguments.insert(found.parameter.clone(), json!(parent));
                arguments.insert(input_name(&tools, name, &found.parameter), input);
                Value::Object(arguments)
            }
            None => input,
        };
        let owner_parent = self
            .parent
            .as_ref()
            .map_or(Uuid::nil(), |parent| parent.owner);
        let other_parent = self
            .parent
            .as_ref()
            .map_or(Uuid::nil(), |parent| parent.other);

        let created = if let Some(name) = tool(&operations.create) {
            for field in self.forged_fields() {
                let forged = with_field(create_body, field, json!(self.other.id()));
                let output = mcp
                    .owner
                    .call_tool(&name, in_parent(&name, owner_parent, forged))
                    .await;
                assert_eq!(
                    output.content["code"], "invalid_arguments",
                    "`{name}` with `{field}` must be rejected: {}",
                    output.content
                );
            }
            if self.parent.is_some() {
                let output = mcp
                    .other
                    .call_tool(&name, in_parent(&name, owner_parent, create_body.clone()))
                    .await;
                assert_eq!(
                    output.content["code"], "not_found",
                    "`{name}` by the other user, under the owner's parent"
                );
                checked.push(format!(
                    "MCP {name}: other user gets not_found under the owner's parent"
                ));
            }
            let output = mcp
                .owner
                .call_tool(&name, in_parent(&name, owner_parent, create_body.clone()))
                .await;
            assert!(
                !output.is_error,
                "`{name}` with the `.create(...)` body: {}",
                output.content
            );
            checked.push(format!("MCP {name}: rejects id and owner fields, creates"));
            output.content
        } else {
            // Created through REST: the tools share the repository.
            let http = self.client(&self.owner);
            let collection = self.collection_in(|parent| parent.owner);
            let (status, created) =
                send(&http, "POST", &collection, Some(create_body.clone())).await;
            assert!(status.is_success(), "POST {collection}: {status}");
            created
        };
        let id = created["id"].clone();
        let by_id = |extra: Option<(&str, Value)>| {
            let mut arguments = Map::new();
            arguments.insert(parameter.clone(), id.clone());
            if let Some((name, value)) = extra {
                arguments.insert(name.to_owned(), value);
            }
            Value::Object(arguments)
        };

        if let Some(name) = tool(&operations.get) {
            let output = mcp.owner.call_tool(&name, by_id(None)).await;
            assert_eq!(output.content, created, "`{name}` by the owner");
            let output = mcp.other.call_tool(&name, by_id(None)).await;
            assert_eq!(
                output.content["code"], "not_found",
                "`{name}` by the other user"
            );
            checked.push(format!(
                "MCP {name}: owner reads it, other user gets not_found"
            ));
        }

        if let Some(name) = tool(&operations.list) {
            let output = mcp
                .owner
                .call_tool(&name, in_parent(&name, owner_parent, json!({})))
                .await;
            assert!(
                contains(&output.content, id.as_str().unwrap_or_default()),
                "`{name}` by the owner"
            );
            let output = mcp
                .other
                .call_tool(&name, in_parent(&name, other_parent, json!({})))
                .await;
            assert!(
                !contains(&output.content, id.as_str().unwrap_or_default()),
                "`{name}` by the other user"
            );
            if self.parent.is_some() {
                let output = mcp
                    .other
                    .call_tool(&name, in_parent(&name, owner_parent, json!({})))
                    .await;
                assert_eq!(
                    output.content["code"], "not_found",
                    "`{name}` by the other user, under the owner's parent"
                );
                checked.push(format!(
                    "MCP {name}: other user gets not_found under the owner's parent"
                ));
            }
            for field in ["owner_id", "user_id"] {
                let output = mcp
                    .owner
                    .call_tool(
                        &name,
                        in_parent(&name, owner_parent, json!({ field: self.other.id() })),
                    )
                    .await;
                assert_eq!(
                    output.content["code"], "invalid_arguments",
                    "`{name}` with `{field}` must be rejected"
                );
            }
            checked.push(format!("MCP {name}: owner-scoped, rejects owner arguments"));
        }

        if let (Some(name), Some(changes)) = (tool(&operations.update), &self.update) {
            let input = input_name(&tools, &name, &parameter);
            let output = mcp
                .other
                .call_tool(&name, by_id(Some((&input, changes.clone()))))
                .await;
            assert_eq!(
                output.content["code"], "not_found",
                "`{name}` by the other user"
            );
            for field in self.forged_fields() {
                let forged = with_field(changes, field, json!(self.other.id()));
                let output = mcp
                    .owner
                    .call_tool(&name, by_id(Some((&input, forged))))
                    .await;
                assert_eq!(
                    output.content["code"], "invalid_arguments",
                    "`{name}` with `{field}` in `{input}` must be rejected"
                );
            }
            let output = mcp
                .owner
                .call_tool(&name, by_id(Some((&input, changes.clone()))))
                .await;
            assert!(
                !output.is_error,
                "`{name}` by the owner: {}",
                output.content
            );
            checked.push(format!(
                "MCP {name}: other user gets not_found, rejects id and owner fields, owner updates"
            ));
        }

        if let Some(name) = tool(&operations.delete) {
            let output = mcp.other.call_tool(&name, by_id(None)).await;
            assert_eq!(
                output.content["code"], "not_found",
                "`{name}` by the other user"
            );
            let output = mcp.owner.call_tool(&name, by_id(None)).await;
            assert!(
                !output.is_error,
                "`{name}` by the owner: {}",
                output.content
            );
            let output = mcp.owner.call_tool(&name, by_id(None)).await;
            assert_eq!(output.content["code"], "not_found", "a second `{name}`");
            checked.push(format!(
                "MCP {name}: other user gets not_found, owner deletes, second delete not_found"
            ));
        }
    }
}

struct Http {
    owner: Router,
    other: Router,
}

struct Mcp {
    owner: McpTestClient,
    other: McpTestClient,
}

/// The update tool's input field: the property that is not the path parameter.
fn input_name(tools: &[Value], name: &str, parameter: &str) -> String {
    let tool = tools
        .iter()
        .find(|tool| tool["name"] == name)
        .expect("listed tool");
    tool["inputSchema"]["properties"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(property, _)| property)
        .find(|property| *property != parameter)
        .unwrap_or_else(|| panic!("`{name}` has no input besides `{parameter}`: {tool}"))
        .clone()
}

fn with_field(body: &Value, field: &str, value: Value) -> Value {
    let mut body = body.clone();
    body.as_object_mut()
        .expect("object body")
        .insert(field.to_owned(), value);
    body
}

/// Whether a page (`{"items": [...]}`) has the item `id`.
fn contains(page: &Value, id: &str) -> bool {
    page["items"]
        .as_array()
        .unwrap_or_else(|| panic!("a listing returns `items`: {page}"))
        .iter()
        .any(|item| item["id"] == id)
}

async fn send(
    router: &Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder().method(method).uri(uri);
    if body.is_some() {
        request = request.header("content-type", "application/json");
    }
    let body = body.map_or_else(Body::empty, |body| Body::from(body.to_string()));
    let response = router
        .clone()
        .oneshot(request.body(body).expect("valid request"))
        .await
        .expect("infallible");
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("readable body");
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, body)
}
