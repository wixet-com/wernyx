//! The notes resource the integration tests share: a user, an in-memory repository that can
//! ignore the owner (the bug the contract must catch), and the DTOs of its operations.

#![allow(dead_code)]

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use validator::Validate;
use wernyx::{
    anyhow, auth::AuthenticatedUser, pagination::PageQuery, schemars::JsonSchema, uuid::Uuid,
};
use wernyx_resource::{
    Owner, Scoped,
    crud::{Create, Delete, Get, List, Resource, Update},
};

#[derive(Clone)]
pub struct User(pub Uuid);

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
    pub id: Uuid,
    pub owner_id: Uuid,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteFilters {}

wernyx::keyset! {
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
    pub notes: Arc<Mutex<Vec<Note>>>,
    pub leaky: Arc<AtomicBool>,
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

#[wernyx::dto]
#[derive(Debug, Deserialize, ToSchema, JsonSchema, Validate)]
#[serde(deny_unknown_fields)]
pub struct NewNote {
    #[validate(length(min = 1, max = 100))]
    pub text: String,
}

#[wernyx::dto]
#[derive(Debug, Deserialize, ToSchema, JsonSchema, Validate)]
#[serde(deny_unknown_fields)]
pub struct NoteChanges {
    #[validate(length(min = 1, max = 100))]
    pub text: Option<String>,
}

#[wernyx::dto]
#[derive(Debug, Deserialize, IntoParams, JsonSchema, Validate)]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields)]
pub struct ListNotesFilters {}

impl From<NewNote> for String {
    fn from(note: NewNote) -> Self {
        note.text
    }
}

impl From<NoteChanges> for Option<String> {
    fn from(changes: NoteChanges) -> Self {
        changes.text
    }
}

impl From<ListNotesFilters> for NoteFilters {
    fn from(_: ListNotesFilters) -> Self {
        NoteFilters {}
    }
}
