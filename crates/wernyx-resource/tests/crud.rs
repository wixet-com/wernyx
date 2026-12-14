//! `Crud` over an in-memory repository: ownership as the scope of every operation, `NotFound`
//! for what is missing or someone else's, and listings whose cursor is bound to the owner.

use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;
use wernyx::{
    anyhow,
    application::ApplicationError,
    auth::{AuthService, AuthenticatedUser, testing},
    axum::extract::FromRef,
    mcp::{Tools, testing::McpTestClient},
    pagination::{PageQuery, PageRequest, PaginationSpec, SortDirection},
    schemars::JsonSchema,
    uuid::Uuid,
};
use wernyx_resource::{
    Owner, Scoped,
    crud::{Create, Crud, Delete, Get, List, Resource, Update},
};

#[derive(Clone, Serialize, ToSchema, JsonSchema)]
struct User {
    id: Uuid,
}

impl AuthenticatedUser for User {
    fn id(&self) -> Uuid {
        self.id
    }
    fn email(&self) -> &str {
        ""
    }
}

fn owner(n: u128) -> Owner {
    Owner::of(&User {
        id: Uuid::from_u128(n),
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, ToSchema, JsonSchema)]
struct Note {
    id: Uuid,
    owner_id: Uuid,
    text: String,
}

struct Changes {
    text: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
enum NoteSort {
    #[default]
    Id,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct NoteFilters {
    text: Option<String>,
}

#[derive(Debug, Clone)]
struct NotePagination;

impl PaginationSpec for NotePagination {
    type Row = Note;
    type Sort = NoteSort;
    type Filters = Scoped<NoteFilters>;
    type Position = Uuid;

    const RESOURCE: &'static str = "notes";

    fn position(row: &Note, _: &NoteSort) -> Uuid {
        row.id
    }

    fn position_matches(_: &Uuid, _: &NoteSort) -> bool {
        true
    }
}

#[derive(Clone, Default)]
struct Notes(Arc<Mutex<Vec<Note>>>);

impl Resource for Notes {
    type Item = Note;
}

impl Create for Notes {
    type New = String;

    async fn create(&self, owner: Owner, text: &String) -> anyhow::Result<Note> {
        let mut notes = self.0.lock().unwrap();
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
        let notes = self.0.lock().unwrap();
        Ok(notes
            .iter()
            .find(|note| note.id == id && note.owner_id == owner.id())
            .cloned())
    }
}

impl Update for Notes {
    type Changes = Changes;

    async fn update(
        &self,
        owner: Owner,
        id: Uuid,
        changes: &Changes,
    ) -> anyhow::Result<Option<Note>> {
        let mut notes = self.0.lock().unwrap();
        let Some(note) = notes
            .iter_mut()
            .find(|note| note.id == id && note.owner_id == owner.id())
        else {
            return Ok(None);
        };
        if let Some(text) = &changes.text {
            note.text.clone_from(text);
        }
        Ok(Some(note.clone()))
    }
}

impl Delete for Notes {
    async fn delete(&self, owner: Owner, id: Uuid) -> anyhow::Result<bool> {
        let mut notes = self.0.lock().unwrap();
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
        let text = &query.filters.filters().text;
        let notes = self.0.lock().unwrap();
        Ok(notes
            .iter()
            .filter(|note| note.owner_id == owner)
            .filter(|note| text.as_ref().is_none_or(|text| note.text.contains(text)))
            .filter(|note| query.after.is_none_or(|after| note.id > after))
            .take(query.fetch_limit() as usize)
            .cloned()
            .collect())
    }
}

fn crud() -> Crud<Notes> {
    Crud::new(
        Notes::default(),
        wernyx::pagination::CursorSigner::from_key([9; 32]),
    )
}

#[tokio::test]
async fn every_operation_is_scoped_by_the_owner() {
    let crud = crud();
    let (ana, bea) = (owner(1), owner(2));
    let note = crud.create(ana, "milk".into()).await.unwrap();
    assert_eq!(note.owner_id, ana.id());

    assert_eq!(crud.get(ana, note.id).await.unwrap(), note);
    assert!(matches!(
        crud.get(bea, note.id).await,
        Err(ApplicationError::NotFound)
    ));
    assert!(matches!(
        crud.get(ana, Uuid::nil()).await,
        Err(ApplicationError::NotFound)
    ));

    let changed = crud
        .update(
            ana,
            note.id,
            Changes {
                text: Some("oat milk".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(changed.text, "oat milk");
    let unchanged = crud
        .update(ana, note.id, Changes { text: None })
        .await
        .unwrap();
    assert_eq!(unchanged.text, "oat milk");
    assert!(matches!(
        crud.update(
            bea,
            note.id,
            Changes {
                text: Some("mine".into())
            }
        )
        .await,
        Err(ApplicationError::NotFound)
    ));

    assert!(matches!(
        crud.delete(bea, note.id).await,
        Err(ApplicationError::NotFound)
    ));
    crud.delete(ana, note.id).await.unwrap();
    assert!(matches!(
        crud.delete(ana, note.id).await,
        Err(ApplicationError::NotFound)
    ));
}

#[tokio::test]
async fn listings_bind_their_cursor_to_the_owner_and_the_filters() {
    let crud = crud();
    let (ana, bea) = (owner(1), owner(2));
    for text in ["milk", "bread", "milk chocolate"] {
        crud.create(ana, text.into()).await.unwrap();
    }
    crud.create(bea, "milk".into()).await.unwrap();

    let mut page = PageRequest::<NoteSort>::first();
    page.limit = 1;
    page.direction = SortDirection::Asc;
    let milk = || NoteFilters {
        text: Some("milk".into()),
    };
    let first = crud.list(ana, page.clone(), milk()).await.unwrap();
    assert_eq!(first.items[0].text, "milk");
    let cursor = first.next_cursor.clone().expect("a second page");

    let mut next = page.clone();
    next.after = Some(cursor);
    let second = crud.list(ana, next.clone(), milk()).await.unwrap();
    assert_eq!(second.items[0].text, "milk chocolate");
    assert!(second.next_cursor.is_none());

    // The same cursor, for another owner or other filters, is rejected.
    assert!(matches!(
        crud.list(bea, next.clone(), milk()).await,
        Err(ApplicationError::InvalidCursor)
    ));
    assert!(matches!(
        crud.list(ana, next, NoteFilters { text: None }).await,
        Err(ApplicationError::InvalidCursor)
    ));
    let theirs = crud
        .list(bea, page, NoteFilters { text: None })
        .await
        .unwrap();
    assert_eq!(theirs.items.len(), 1);
    assert_eq!(theirs.items[0].owner_id, bea.id());
}

mod get_note {
    use super::*;

    /// Returns one of the user's notes.
    #[wernyx_resource::operation(http(get = "/notes/{id}", not_found = "Note not found"), mcp)]
    pub async fn get_note(
        crud: Crud<Notes>,
        user: Arc<User>,
        id: Uuid,
    ) -> Result<Note, ApplicationError> {
        crud.get(Owner::of(&*user), id).await
    }
}

#[tokio::test]
async fn generated_operations_call_crud_with_the_users_owner() {
    let crud = crud();
    let ana = User {
        id: Uuid::from_u128(1),
    };
    let note = crud.create(Owner::of(&ana), "milk".into()).await.unwrap();
    crud.create(owner(2), "bread".into()).await.unwrap();

    // The handler is an axum handler (its future is `Send`), with `Crud` from the state.
    #[derive(Clone)]
    struct State {
        crud: Crud<Notes>,
        auth: AuthService<User>,
    }
    impl FromRef<State> for Crud<Notes> {
        fn from_ref(state: &State) -> Self {
            state.crud.clone()
        }
    }
    impl FromRef<State> for AuthService<User> {
        fn from_ref(state: &State) -> Self {
            state.auth.clone()
        }
    }
    let (_, openapi): (wernyx::axum::Router, _) =
        wernyx::utoipa_axum::router::OpenApiRouter::<State>::new()
            .routes(wernyx::routes!(get_note::handler))
            .with_state(State {
                crud: crud.clone(),
                auth: testing::authenticated(ana.clone()),
            })
            .split_for_parts();
    assert!(openapi.paths.paths.contains_key("/notes/{id}"));

    let client = McpTestClient::authenticated(ana, Tools::new().tool(get_note::tool(crud)));
    let found = client.call_tool("get_note", json!({ "id": note.id })).await;
    assert_eq!(found.content["text"], "milk");
    let other = client
        .call_tool("get_note", json!({ "id": Uuid::from_u128(101) }))
        .await;
    assert_eq!(other.content["code"], "not_found");
}
