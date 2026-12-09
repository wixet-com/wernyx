//! `resource!`: a full CRUD meets the owned-resource contract, a partial one exposes only what
//! it lists, and custom operations share the router and the tools with the generated ones.

mod common;

use std::sync::{Arc, atomic::Ordering};

use common::*;
use serde_json::{Value, json};
use wx_api::{
    application::ApplicationError,
    auth::{AuthService, testing},
    mcp::testing::McpTestClient,
    pagination::CursorSigner,
    utoipa::openapi::OpenApi,
    uuid::Uuid,
};
use wx_resource::{
    Owner, ResourceState,
    crud::{Create, Crud, Get, List, Resource},
    testing::OwnedResource,
};

fn crud(notes: Notes) -> Crud<Notes> {
    Crud::new(notes, CursorSigner::from_key([3; 32]))
}

/// Every CRUD operation, generated.
mod full {
    use super::*;

    wx_resource::resource! {
        /// The user's notes.
        pub Notes<R: Create + Get + List>: Note {
            path: "/notes",
            user: User,
            operations: [
                list(ListNotesFilters, pagination = NotePagination),
                get,
                create(NewNote),
                update(NoteChanges),
                delete,
            ],
        }
    }
}

fn contract(notes: Notes) -> OwnedResource<User> {
    let crud = crud(notes);
    let for_tools = crud.clone();
    OwnedResource::new(
        "/notes",
        User(Uuid::from_u128(1)),
        User(Uuid::from_u128(2)),
        move |auth| full::Notes::router(ResourceState::new(crud.clone(), auth)),
    )
    .tools(move || full::Notes::tools(&ResourceState::new(for_tools.clone(), testing::anonymous())))
    .create(json!({ "text": "milk" }))
    .update(json!({ "text": "oat milk" }))
}

#[tokio::test]
async fn a_generated_crud_meets_the_owned_resource_contract() {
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
async fn a_generated_crud_over_a_repository_that_ignores_the_owner_fails_it() {
    let notes = Notes::default();
    notes.leaky.store(true, Ordering::Relaxed);
    contract(notes).check().await;
}

fn openapi(router: wx_api::utoipa_axum::router::OpenApiRouter) -> OpenApi {
    router.split_for_parts().1
}

/// `METHOD path` of every operation in the document, sorted.
fn operations(openapi: &OpenApi) -> Vec<String> {
    let mut operations: Vec<String> = openapi
        .paths
        .paths
        .iter()
        .flat_map(|(path, item)| {
            [
                ("GET", item.get.is_some()),
                ("POST", item.post.is_some()),
                ("PUT", item.put.is_some()),
                ("PATCH", item.patch.is_some()),
                ("DELETE", item.delete.is_some()),
            ]
            .into_iter()
            .filter(|(_, present)| *present)
            .map(move |(method, _)| format!("{method} {path}"))
        })
        .collect();
    operations.sort();
    operations
}

async fn tool_names(tools: wx_api::mcp::Tools<User>) -> Vec<String> {
    McpTestClient::authenticated(User(Uuid::from_u128(1)), tools)
        .list_tools()
        .await
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_owned())
        .collect()
}

/// Read-only, declared in a child module that names the types relative to it (`super::`): the
/// generated modules, one level deeper, still find them.
mod read_only {
    pub mod declared {
        use super::super::User;

        wx_resource::resource! {
            pub Notes<R: wx_resource::crud::Get + wx_resource::crud::List>: super::super::Note {
                path: "/notes",
                tag: "Read-only notes",
                user: User,
                operations: [
                    get,
                    /// Lists the user's notes, newest first.
                    list(super::super::ListNotesFilters, pagination = super::super::NotePagination),
                ],
            }
        }
    }
}

#[tokio::test]
async fn a_partial_crud_exposes_only_the_operations_it_lists() {
    let state = ResourceState::new(crud(Notes::default()), testing::anonymous());
    let openapi = openapi(read_only::declared::Notes::router(state.clone()));
    assert_eq!(operations(&openapi), ["GET /notes", "GET /notes/{id}"]);
    assert_eq!(
        tool_names(read_only::declared::Notes::tools(&state)).await,
        ["get_note", "list_notes"]
    );

    let get = openapi.paths.paths["/notes/{id}"].get.as_ref().unwrap();
    assert_eq!(get.operation_id.as_deref(), Some("get_note"));
    assert_eq!(
        get.tags.as_deref(),
        Some(&["Read-only notes".to_owned()][..])
    );
    assert_eq!(
        get.summary.as_deref(),
        Some("Returns one of the authenticated user's notes by id.")
    );
    assert_eq!(
        get.description.as_deref(),
        Some("A missing note and another user's note both answer `not_found`.")
    );
    let list = openapi.paths.paths["/notes"].get.as_ref().unwrap();
    assert_eq!(
        list.summary.as_deref(),
        Some("Lists the user's notes, newest first.")
    );
}

/// The repository port of a module: what its custom operations need, besides the operations'
/// traits.
pub trait NoteRepository:
    Create<New = String>
    + Get
    + List<Pagination = NotePagination, Filters = NoteFilters>
    + Resource<Item = Note>
{
}

impl<R> NoteRepository for R where
    R: Create<New = String>
        + Get
        + List<Pagination = NotePagination, Filters = NoteFilters>
        + Resource<Item = Note>
{
}

/// The state of a resource whose custom operations need more than `Crud`.
#[derive(Clone, wx_api::FromRef)]
pub struct NotesState<R> {
    crud: Crud<R>,
    shares: Shares,
    auth: AuthService<User>,
}

/// What a custom operation uses besides `Crud`: here, the base of the share links.
#[derive(Clone)]
pub struct Shares(&'static str);

#[derive(Debug, serde::Serialize, utoipa::ToSchema, schemars::JsonSchema)]
pub struct ShareLink {
    url: String,
}

/// Generated `get`, `list` and `delete`; `create` is custom (its own rule), and `share` and a
/// REST-only `export` are custom operations on paths of their own.
mod custom {
    use super::*;

    wx_resource::resource! {
        /// Notes with custom operations.
        pub Notes<R: NoteRepository>: Note {
            path: "/notes",
            user: User,
            state: NotesState<R>,
            operations: [list(ListNotesFilters, pagination = NotePagination), get, delete],
            custom: [create_note<R>, share_note<R>, export_notes<R>],
        }
    }

    pub mod create_note {
        use super::*;

        /// Creates a note; its text is stored in upper case (the rule the generated `create`
        /// does not have).
        #[wx_resource::operation(
            http(post = "/notes", tag = "Notes", response = "Note created"),
            mcp(additive)
        )]
        pub async fn create_note<R: NoteRepository>(
            crud: Crud<R>,
            user: Arc<User>,
            note: NewNote,
        ) -> Result<Note, ApplicationError> {
            crud.create(Owner::of(&*user), note.text.to_uppercase())
                .await
        }
    }

    pub mod share_note {
        use super::*;

        /// Returns a link to share one of the user's notes.
        #[wx_resource::operation(
            http(
                post = "/notes/{id}/share",
                tag = "Notes",
                response = "Share link",
                not_found = "Note not found"
            ),
            mcp(idempotent)
        )]
        pub async fn share_note<R: NoteRepository>(
            state: NotesState<R>,
            user: Arc<User>,
            id: Uuid,
        ) -> Result<ShareLink, ApplicationError> {
            let note = state.crud.get(Owner::of(&*user), id).await?;
            Ok(ShareLink {
                url: format!("{}/{}", state.shares.0, note.id),
            })
        }
    }

    pub mod export_notes {
        use super::*;

        /// Exports the user's notes; only through REST.
        #[wx_resource::operation(http(
            get = "/notes/export",
            tag = "Notes",
            response = "Exported notes"
        ))]
        pub async fn export_notes<R: NoteRepository>(
            crud: Crud<R>,
            user: Arc<User>,
        ) -> Result<Vec<Note>, ApplicationError> {
            let page = crud
                .list(
                    Owner::of(&*user),
                    wx_api::pagination::PageRequest::first(),
                    NoteFilters {},
                )
                .await?;
            Ok(page.items)
        }
    }
}

fn custom_state(auth: AuthService<User>) -> NotesState<Notes> {
    NotesState {
        crud: crud(Notes::default()),
        shares: Shares("https://notes.test/shared"),
        auth,
    }
}

#[tokio::test]
async fn custom_operations_share_the_router_and_the_tools_with_the_generated_ones() {
    let state = custom_state(testing::anonymous());
    let openapi = openapi(custom::Notes::router(state.clone()));
    assert_eq!(
        operations(&openapi),
        [
            "DELETE /notes/{id}",
            "GET /notes",
            "GET /notes/export",
            "GET /notes/{id}",
            "POST /notes",
            "POST /notes/{id}/share",
        ]
    );
    let create = openapi.paths.paths["/notes"].post.as_ref().unwrap();
    assert_eq!(create.operation_id.as_deref(), Some("create_note"));
    assert!(
        create.summary.as_deref().unwrap().contains("upper case"),
        "the custom create replaces the generated one"
    );
    // `export_notes` has no tool: it is only exposed through REST.
    assert_eq!(
        tool_names(custom::Notes::tools(&state)).await,
        [
            "list_notes",
            "get_note",
            "delete_note",
            "create_note",
            "share_note"
        ]
    );
}

#[tokio::test]
async fn custom_operations_run_with_the_resource_state() {
    let state = custom_state(testing::anonymous());
    let client =
        McpTestClient::authenticated(User(Uuid::from_u128(1)), custom::Notes::tools(&state));
    let created = client
        .call_tool("create_note", json!({ "text": "milk" }))
        .await;
    assert!(!created.is_error, "{:?}", created.content);
    assert_eq!(created.content["text"], "MILK");
    let id = created.content["id"].as_str().unwrap().to_owned();

    let shared = client.call_tool("share_note", json!({ "id": id })).await;
    assert!(!shared.is_error, "{:?}", shared.content);
    assert_eq!(
        shared.content["url"],
        Value::String(format!("https://notes.test/shared/{id}"))
    );

    let other =
        McpTestClient::authenticated(User(Uuid::from_u128(2)), custom::Notes::tools(&state));
    let denied = other.call_tool("share_note", json!({ "id": id })).await;
    assert!(denied.is_error);
    assert_eq!(denied.content["code"], "not_found");
}
