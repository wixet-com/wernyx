//! `testing::OwnedResource` against a complete notes resource: it passes, and the same resource
//! with a repository that ignores the owner fails it.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::{IntoParams, ToSchema};
use validator::Validate;
use wx_api::{
    anyhow,
    application::ApplicationError,
    auth::{AuthService, AuthenticatedUser},
    mcp::Tools,
    pagination::{CursorPage, CursorSigner, ListQuery, PageQuery},
    schemars::JsonSchema,
    utoipa_axum::router::OpenApiRouter,
    uuid::Uuid,
};
use wx_resource::{
    Owner, Scoped,
    crud::{Create, Crud, Delete, Get, List, Resource, Update},
    testing::OwnedResource,
};

#[derive(Clone)]
pub struct User(Uuid);

impl AuthenticatedUser for User {
    fn id(&self) -> Uuid {
        self.0
    }
    fn email(&self) -> &str {
        ""
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, ToSchema, JsonSchema)]
pub struct Note {
    id: Uuid,
    owner_id: Uuid,
    text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteFilters {}

wx_api::keyset! {
    pub NotePagination {
        row: Note,
        resource: "notes",
        filters: Scoped<NoteFilters>,
        id: Uuid,
    }
}

/// The repository; with `leaky`, `get` ignores the owner (the bug the contract must catch).
#[derive(Clone, Default)]
pub struct Notes {
    notes: Arc<Mutex<Vec<Note>>>,
    leaky: Arc<AtomicBool>,
}

impl Resource for Notes {
    type Item = Note;
}

impl Create for Notes {
    type New = String;
    async fn create(&self, owner: Owner, text: &String) -> anyhow::Result<Note> {
        let mut notes = self.notes.lock().unwrap();
        let note = Note {
            id: Uuid::from_u128(notes.len() as u128 + 100),
            owner_id: owner.id(),
            text: text.clone(),
        };
        notes.push(note.clone());
        Ok(note)
    }
}

impl Get for Notes {
    async fn get(&self, owner: Owner, id: Uuid) -> anyhow::Result<Option<Note>> {
        let leaky = self.leaky.load(Ordering::Relaxed);
        Ok(self
            .notes
            .lock()
            .unwrap()
            .iter()
            .find(|note| note.id == id && (leaky || note.owner_id == owner.id()))
            .cloned())
    }
}

impl Update for Notes {
    type Changes = Option<String>;
    async fn update(
        &self,
        owner: Owner,
        id: Uuid,
        text: &Option<String>,
    ) -> anyhow::Result<Option<Note>> {
        let mut notes = self.notes.lock().unwrap();
        let Some(note) = notes
            .iter_mut()
            .find(|note| note.id == id && note.owner_id == owner.id())
        else {
            return Ok(None);
        };
        if let Some(text) = text {
            note.text.clone_from(text);
        }
        Ok(Some(note.clone()))
    }
}

impl Delete for Notes {
    async fn delete(&self, owner: Owner, id: Uuid) -> anyhow::Result<bool> {
        let mut notes = self.notes.lock().unwrap();
        let before = notes.len();
        notes.retain(|note| !(note.id == id && note.owner_id == owner.id()));
        Ok(notes.len() < before)
    }
}

impl List for Notes {
    type Pagination = NotePagination;
    type Filters = NoteFilters;
    async fn list(&self, query: &PageQuery<NotePagination>) -> anyhow::Result<Vec<Note>> {
        let owner = query.filters.owner().id();
        let after = query.after.as_ref().map(|NotePosition::Id { id }| *id);
        let mut notes: Vec<Note> = self
            .notes
            .lock()
            .unwrap()
            .iter()
            .filter(|note| note.owner_id == owner)
            .cloned()
            .collect();
        notes.sort_by_key(|note| std::cmp::Reverse(note.id));
        Ok(notes
            .into_iter()
            .filter(|note| after.is_none_or(|after| note.id < after))
            .take(query.fetch_limit() as usize)
            .collect())
    }
}

#[wx_api::dto]
#[derive(Debug, Deserialize, ToSchema, JsonSchema, Validate)]
#[serde(deny_unknown_fields)]
pub struct NewNote {
    #[validate(length(min = 1, max = 100))]
    text: String,
}

#[wx_api::dto]
#[derive(Debug, Deserialize, ToSchema, JsonSchema, Validate)]
#[serde(deny_unknown_fields)]
pub struct NoteChanges {
    #[validate(length(min = 1, max = 100))]
    text: Option<String>,
}

#[wx_api::dto]
#[derive(Debug, Deserialize, IntoParams, JsonSchema, Validate)]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields)]
pub struct ListNotesFilters {}

mod create_note {
    use super::*;
    /// Creates a note.
    #[wx_resource::operation(http(post = "/notes", response = "Note created"), mcp(additive))]
    pub async fn create_note(
        crud: Crud<Notes>,
        user: Arc<User>,
        note: NewNote,
    ) -> Result<Note, ApplicationError> {
        crud.create(Owner::of(&*user), note.text).await
    }
}

mod list_notes {
    use super::*;
    /// Lists the user's notes.
    #[wx_resource::operation(http(get = "/notes", response = "Page of notes"), mcp)]
    pub async fn list_notes(
        crud: Crud<Notes>,
        user: Arc<User>,
        query: ListQuery<NoteSort, ListNotesFilters>,
    ) -> Result<CursorPage<Note>, ApplicationError> {
        crud.list(Owner::of(&*user), query.page, NoteFilters {})
            .await
    }
}

mod get_note {
    use super::*;
    /// Returns one of the user's notes.
    #[wx_resource::operation(http(get = "/notes/{id}", not_found = "Note not found"), mcp)]
    pub async fn get_note(
        crud: Crud<Notes>,
        user: Arc<User>,
        id: Uuid,
    ) -> Result<Note, ApplicationError> {
        crud.get(Owner::of(&*user), id).await
    }
}

mod update_note {
    use super::*;
    /// Changes one of the user's notes.
    #[wx_resource::operation(
        http(patch = "/notes/{id}", not_found = "Note not found"),
        mcp(idempotent)
    )]
    pub async fn update_note(
        crud: Crud<Notes>,
        user: Arc<User>,
        id: Uuid,
        changes: NoteChanges,
    ) -> Result<Note, ApplicationError> {
        crud.update(Owner::of(&*user), id, changes.text).await
    }
}

mod delete_note {
    use super::*;
    /// Deletes one of the user's notes.
    #[wx_resource::operation(http(delete = "/notes/{id}", not_found = "Note not found"), mcp)]
    pub async fn delete_note(
        crud: Crud<Notes>,
        user: Arc<User>,
        id: Uuid,
    ) -> Result<(), ApplicationError> {
        crud.delete(Owner::of(&*user), id).await
    }
}

#[derive(Clone, wx_api::FromRef)]
struct State {
    crud: Crud<Notes>,
    auth: AuthService<User>,
}

fn router(crud: Crud<Notes>, auth: AuthService<User>) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(wx_api::routes!(create_note::handler, list_notes::handler))
        .routes(wx_api::routes!(
            get_note::handler,
            update_note::handler,
            delete_note::handler,
        ))
        .with_state(State { crud, auth })
}

fn tools(crud: Crud<Notes>) -> Tools<User> {
    Tools::new()
        .tool(create_note::tool(crud.clone()))
        .tool(list_notes::tool(crud.clone()))
        .tool(get_note::tool(crud.clone()))
        .tool(update_note::tool(crud.clone()))
        .tool(delete_note::tool(crud))
}

fn contract(notes: Notes) -> OwnedResource<User> {
    let crud = Crud::new(notes, CursorSigner::from_key([3; 32]));
    let for_tools = crud.clone();
    OwnedResource::new(
        "/notes",
        User(Uuid::from_u128(1)),
        User(Uuid::from_u128(2)),
        move |auth| router(crud.clone(), auth),
    )
    .tools(move || tools(for_tools.clone()))
    .create(json!({ "text": "milk" }))
    .update(json!({ "text": "oat milk" }))
}

#[tokio::test]
async fn an_owned_resource_meets_the_contract() {
    let checked = contract(Notes::default()).check().await;
    for expected in [
        "REST DELETE /notes/{id}: 401 anonymous, 403 unlinked",
        "REST POST /notes: rejects id and owner fields (422)",
        "REST GET /notes: owner-scoped, rejects owner filters (400), cursor bound to the owner",
        "REST PATCH /notes/{id}: other user gets 404, rejects id and owner fields (422), owner updates",
        "MCP create_note: needs mcp:write",
        "MCP list_notes: works with mcp:read",
        "MCP get_note: owner reads it, other user gets not_found",
        "MCP update_note: other user gets not_found, rejects id and owner fields, owner updates",
        "MCP delete_note: other user gets not_found, owner deletes, second delete not_found",
    ] {
        assert!(
            checked.iter().any(|check| check == expected),
            "`{expected}` not checked: {checked:#?}"
        );
    }
}

#[tokio::test]
#[should_panic(expected = "by the other user")]
async fn a_repository_that_ignores_the_owner_fails_it() {
    let notes = Notes::default();
    notes.leaky.store(true, Ordering::Relaxed);
    contract(notes).check().await;
}
