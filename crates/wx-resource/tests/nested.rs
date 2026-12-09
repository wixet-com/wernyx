//! A collection nested in a parent (`resource!`'s `parent`): tasks in the user's folders. Listing
//! and creating are under the folder, the task's own operations at `/tasks/{id}`; another
//! user's folder or a missing one answers `not_found`, and a folder with tasks cannot be deleted
//! (`409 in_use`).

mod common;

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use common::User;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tower::ServiceExt;
use utoipa::{IntoParams, ToSchema};
use validator::Validate;
use wx_api::{
    anyhow,
    auth::testing,
    axum::{
        Router,
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    },
    mcp::testing::McpTestClient,
    pagination::{CursorSigner, PageQuery},
    schemars::JsonSchema,
    uuid::Uuid,
};
use wx_resource::{
    Owner, ResourceState, ScopedIn,
    crud::{Create, CreateIn, Crud, Delete, Get, InUse, ListIn, Resource, Update},
    testing::OwnedResource,
};

const ANA: Uuid = Uuid::from_u128(1);
const LUIS: Uuid = Uuid::from_u128(2);
/// Ana's folders and Luis's, in the store from the start.
const ANA_FOLDER: Uuid = Uuid::from_u128(11);
const ANA_OTHER_FOLDER: Uuid = Uuid::from_u128(12);
const LUIS_FOLDER: Uuid = Uuid::from_u128(21);

#[derive(Debug, Clone, PartialEq, Serialize, ToSchema, JsonSchema)]
pub struct Folder {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, ToSchema, JsonSchema)]
pub struct Task {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub folder_id: Uuid,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskFilters {}

wx_api::keyset! {
    pub TaskPagination {
        row: Task,
        resource: "tasks",
        filters: ScopedIn<TaskFilters>,
        id: Uuid,
    }
}

/// Folders and tasks, shared by both repositories like two tables of one database. With
/// `leaky`, creating a task does not check whose folder it is (the bug the contract must
/// catch).
#[derive(Clone)]
pub struct Store {
    folders: Arc<Mutex<Vec<Folder>>>,
    tasks: Arc<Mutex<Vec<Task>>>,
    leaky: Arc<AtomicBool>,
}

impl Default for Store {
    fn default() -> Self {
        let folder = |id, owner_id| Folder {
            id,
            owner_id,
            name: "Inbox".into(),
        };
        Self {
            folders: Arc::new(Mutex::new(vec![
                folder(ANA_FOLDER, ANA),
                folder(ANA_OTHER_FOLDER, ANA),
                folder(LUIS_FOLDER, LUIS),
            ])),
            tasks: Arc::default(),
            leaky: Arc::default(),
        }
    }
}

impl Store {
    fn owns_folder(&self, owner: Owner, folder: Uuid) -> bool {
        self.leaky.load(Ordering::Relaxed)
            || self
                .folders
                .lock()
                .unwrap()
                .iter()
                .any(|found| found.id == folder && found.owner_id == owner.id())
    }
}

#[derive(Clone, Default)]
pub struct Folders(Store);

impl Resource for Folders {
    type Item = Folder;
}

impl Create for Folders {
    type New = String;
    async fn create(&self, owner: Owner, name: &String) -> anyhow::Result<Folder> {
        let mut folders = self.0.folders.lock().unwrap();
        let folder = Folder {
            id: Uuid::from_u128(folders.len() as u128 + 100),
            owner_id: owner.id(),
            name: name.clone(),
        };
        folders.push(folder.clone());
        Ok(folder)
    }
}

impl Delete for Folders {
    /// Like an `ON DELETE RESTRICT` foreign key: a folder with tasks is in use.
    async fn delete(&self, owner: Owner, id: Uuid) -> anyhow::Result<bool> {
        if self
            .0
            .tasks
            .lock()
            .unwrap()
            .iter()
            .any(|task| task.folder_id == id)
        {
            return Err(InUse.into());
        }
        let mut folders = self.0.folders.lock().unwrap();
        let before = folders.len();
        folders.retain(|folder| !(folder.id == id && folder.owner_id == owner.id()));
        Ok(folders.len() < before)
    }
}

#[derive(Clone, Default)]
pub struct Tasks(Store);

impl Resource for Tasks {
    type Item = Task;
}

impl CreateIn for Tasks {
    type New = String;
    async fn create_in(
        &self,
        owner: Owner,
        folder: Uuid,
        text: &String,
    ) -> anyhow::Result<Option<Task>> {
        if !self.0.owns_folder(owner, folder) {
            return Ok(None);
        }
        let mut tasks = self.0.tasks.lock().unwrap();
        let task = Task {
            id: Uuid::from_u128(tasks.len() as u128 + 1000),
            owner_id: owner.id(),
            folder_id: folder,
            text: text.clone(),
        };
        tasks.push(task.clone());
        Ok(Some(task))
    }
}

impl ListIn for Tasks {
    type Pagination = TaskPagination;
    type Filters = TaskFilters;
    async fn list_in(
        &self,
        query: &PageQuery<TaskPagination>,
    ) -> anyhow::Result<Option<Vec<Task>>> {
        let (owner, folder) = (query.filters.owner(), query.filters.parent());
        if !self.0.owns_folder(owner, folder) {
            return Ok(None);
        }
        let after = query.after.as_ref().map(|TaskPosition::Id { id }| *id);
        let mut tasks: Vec<Task> = self
            .0
            .tasks
            .lock()
            .unwrap()
            .iter()
            .filter(|task| task.folder_id == folder && task.owner_id == owner.id())
            .filter(|task| after.is_none_or(|after| task.id < after))
            .cloned()
            .collect();
        tasks.sort_by_key(|task| std::cmp::Reverse(task.id));
        tasks.truncate(query.fetch_limit() as usize);
        Ok(Some(tasks))
    }
}

impl Get for Tasks {
    async fn get(&self, owner: Owner, id: Uuid) -> anyhow::Result<Option<Task>> {
        Ok(self
            .0
            .tasks
            .lock()
            .unwrap()
            .iter()
            .find(|task| task.id == id && task.owner_id == owner.id())
            .cloned())
    }
}

impl Update for Tasks {
    type Changes = Option<String>;
    async fn update(
        &self,
        owner: Owner,
        id: Uuid,
        text: &Option<String>,
    ) -> anyhow::Result<Option<Task>> {
        let mut tasks = self.0.tasks.lock().unwrap();
        let Some(task) = tasks
            .iter_mut()
            .find(|task| task.id == id && task.owner_id == owner.id())
        else {
            return Ok(None);
        };
        if let Some(text) = text {
            task.text.clone_from(text);
        }
        Ok(Some(task.clone()))
    }
}

impl Delete for Tasks {
    async fn delete(&self, owner: Owner, id: Uuid) -> anyhow::Result<bool> {
        let mut tasks = self.0.tasks.lock().unwrap();
        let before = tasks.len();
        tasks.retain(|task| !(task.id == id && task.owner_id == owner.id()));
        Ok(tasks.len() < before)
    }
}

#[wx_api::dto]
#[derive(Debug, Deserialize, ToSchema, JsonSchema, Validate)]
#[serde(deny_unknown_fields)]
pub struct NewFolder {
    #[validate(length(min = 1, max = 100))]
    pub name: String,
}

#[wx_api::dto]
#[derive(Debug, Deserialize, ToSchema, JsonSchema, Validate)]
#[serde(deny_unknown_fields)]
pub struct NewTask {
    #[validate(length(min = 1, max = 100))]
    pub text: String,
}

#[wx_api::dto]
#[derive(Debug, Deserialize, ToSchema, JsonSchema, Validate)]
#[serde(deny_unknown_fields)]
pub struct TaskChanges {
    #[validate(length(min = 1, max = 100))]
    pub text: Option<String>,
}

#[wx_api::dto]
#[derive(Debug, Deserialize, IntoParams, JsonSchema, Validate)]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields)]
pub struct ListTasksFilters {}

impl From<NewFolder> for String {
    fn from(folder: NewFolder) -> Self {
        folder.name
    }
}

impl From<NewTask> for String {
    fn from(task: NewTask) -> Self {
        task.text
    }
}

impl From<TaskChanges> for Option<String> {
    fn from(changes: TaskChanges) -> Self {
        changes.text
    }
}

impl From<ListTasksFilters> for TaskFilters {
    fn from(_: ListTasksFilters) -> Self {
        TaskFilters {}
    }
}

mod resources {
    use super::*;

    wx_resource::resource! {
        /// The user's folders: a folder with tasks cannot be deleted.
        pub Folders<R>: Folder {
            path: "/folders",
            user: User,
            operations: [create(NewFolder), delete(in_use)],
        }
    }

    wx_resource::resource! {
        /// The tasks in the user's folders.
        pub Tasks<R>: Task {
            parent: "/folders/{folder_id}",
            path: "/tasks",
            user: User,
            operations: [
                list(ListTasksFilters, pagination = TaskPagination),
                get,
                create(NewTask),
                update(TaskChanges),
                delete,
            ],
        }
    }
}

fn signer() -> CursorSigner {
    CursorSigner::from_key([5; 32])
}

fn contract(store: Store) -> OwnedResource<User> {
    let crud = Crud::new(Tasks(store), signer());
    let for_tools = crud.clone();
    OwnedResource::new(
        "/folders/{folder_id}/tasks",
        User(ANA),
        User(LUIS),
        move |auth| resources::Tasks::router(ResourceState::new(crud.clone(), auth)),
    )
    .parent(ANA_FOLDER, LUIS_FOLDER)
    .tools(move || {
        resources::Tasks::tools(&ResourceState::new(for_tools.clone(), testing::anonymous()))
    })
    .create(json!({ "text": "buy milk" }))
    .update(json!({ "text": "buy oat milk" }))
}

#[tokio::test]
async fn a_nested_collection_meets_the_owned_resource_contract() {
    let checked = contract(Store::default()).check().await;
    for expected in [
        "REST GET /folders/{folder_id}/tasks: 401 anonymous, 403 unlinked",
        "REST DELETE /tasks/{id}: 401 anonymous, 403 unlinked",
        "REST POST /folders/{folder_id}/tasks: rejects id and owner fields (422)",
        "REST POST /folders/{folder_id}/tasks: 404 under another user's parent or a missing one",
        "REST GET /folders/{folder_id}/tasks: 404 under another user's parent or a missing one",
        "REST GET /folders/{folder_id}/tasks: owner-scoped, rejects owner filters (400), cursor bound to the owner",
        "REST GET /tasks/{id}: owner reads it, other user gets 404",
        "REST PATCH /tasks/{id}: other user gets 404, rejects id and owner fields (422), owner updates",
        "REST DELETE /tasks/{id}: other user gets 404, owner deletes, second delete 404",
        "MCP create_task: other user gets not_found under the owner's parent",
        "MCP create_task: rejects id and owner fields, creates",
        "MCP list_tasks: other user gets not_found under the owner's parent",
        "MCP list_tasks: owner-scoped, rejects owner arguments",
        "MCP get_task: owner reads it, other user gets not_found",
        "MCP delete_task: other user gets not_found, owner deletes, second delete not_found",
    ] {
        assert!(
            checked.iter().any(|check| check == expected),
            "`{expected}` not checked: {checked:#?}"
        );
    }
}

#[tokio::test]
#[should_panic(expected = "by the other user, under the owner's parent")]
async fn a_repository_that_ignores_the_parents_owner_fails_the_contract() {
    let store = Store::default();
    store.leaky.store(true, Ordering::Relaxed);
    contract(store).check().await;
}

fn tasks_router(store: Store, user: Uuid) -> Router {
    resources::Tasks::router(ResourceState::new(
        Crud::new(Tasks(store), signer()),
        testing::authenticated(User(user)),
    ))
    .split_for_parts()
    .0
}

async fn send(
    router: &Router,
    method: &str,
    uri: &str,
    body: Option<serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    let mut request = Request::builder().method(method).uri(uri);
    if body.is_some() {
        request = request.header("content-type", "application/json");
    }
    let body = body.map_or_else(Body::empty, |body| Body::from(body.to_string()));
    let response = router
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

#[tokio::test]
async fn a_cursor_is_bound_to_its_parent() {
    let ana = tasks_router(Store::default(), ANA);
    for text in ["one", "two"] {
        let (status, _) = send(
            &ana,
            "POST",
            &format!("/folders/{ANA_FOLDER}/tasks"),
            Some(json!({ "text": text })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }
    let (_, page) = send(
        &ana,
        "GET",
        &format!("/folders/{ANA_FOLDER}/tasks?limit=1"),
        None,
    )
    .await;
    let cursor = page["next_cursor"].as_str().unwrap();
    let (status, _) = send(
        &ana,
        "GET",
        &format!("/folders/{ANA_FOLDER}/tasks?limit=1&after={cursor}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = send(
        &ana,
        "GET",
        &format!("/folders/{ANA_OTHER_FOLDER}/tasks?limit=1&after={cursor}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn a_parent_with_children_is_in_use() {
    let store = Store::default();
    let folders = resources::Folders::router(ResourceState::new(
        Crud::new(Folders(store.clone()), signer()),
        testing::authenticated(User(ANA)),
    ));
    let (folders, openapi) = folders.split_for_parts();
    let delete = openapi.paths.paths["/folders/{id}"]
        .delete
        .as_ref()
        .unwrap();
    let conflict = serde_json::to_value(&delete.responses.responses["409"]).unwrap();
    assert!(
        conflict.to_string().contains("in_use"),
        "the 409 documents its code: {conflict}"
    );

    let tasks = tasks_router(store.clone(), ANA);
    let (_, task) = send(
        &tasks,
        "POST",
        &format!("/folders/{ANA_FOLDER}/tasks"),
        Some(json!({ "text": "one" })),
    )
    .await;
    let (status, body) = send(&folders, "DELETE", &format!("/folders/{ANA_FOLDER}"), None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "in_use");

    let tools = resources::Folders::tools(&ResourceState::new(
        Crud::new(Folders(store.clone()), signer()),
        testing::anonymous(),
    ));
    let output = McpTestClient::authenticated(User(ANA), tools)
        .call_tool("delete_folder", json!({ "id": ANA_FOLDER }))
        .await;
    assert!(output.is_error);
    assert_eq!(output.content["code"], "in_use");

    let (status, _) = send(
        &tasks,
        "DELETE",
        &format!("/tasks/{}", task["id"].as_str().unwrap()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = send(&folders, "DELETE", &format!("/folders/{ANA_FOLDER}"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}
