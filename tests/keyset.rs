//! `wx_api::keyset!` keeps the formats of a hand-written specification: the sort's JSON and
//! schema, and the position inside cursors, so cursors issued before adopting it stay valid.

use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;
use wx_api::pagination::{CursorSigner, PageQuery, PageRequest, PaginationSpec, SortDirection};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserFilters {
    first_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UserRecord {
    id: Uuid,
    first_name: String,
    last_name: String,
    email: String,
}

wx_api::keyset! {
    /// Users by id, first name or last name.
    pub UserPagination {
        row: UserRecord,
        resource: "users",
        filters: UserFilters,
        id: Uuid,
        sort: { first_name: String, last_name: String },
    }
}

fn user(id: u128, first_name: &str) -> UserRecord {
    UserRecord {
        id: Uuid::from_u128(id),
        first_name: first_name.into(),
        last_name: "Last".into(),
        email: String::new(),
    }
}

#[test]
fn sort_and_position_keep_the_hand_written_json() {
    assert_eq!(
        serde_json::to_value(UserSort::FirstName).unwrap(),
        json!("first_name")
    );
    assert_eq!(
        serde_json::from_value::<UserSort>(json!("last_name")).unwrap(),
        UserSort::LastName
    );
    assert!(serde_json::from_value::<UserSort>(json!("email")).is_err());
    assert_eq!(UserSort::default(), UserSort::Id);

    let row = user(7, "Ada");
    let id = row.id;
    assert_eq!(
        serde_json::to_value(UserPagination::position(&row, &UserSort::FirstName)).unwrap(),
        json!({ "field": "first_name", "value": "Ada", "id": id })
    );
    assert_eq!(
        serde_json::to_value(UserPagination::position(&row, &UserSort::Id)).unwrap(),
        json!({ "field": "id", "id": id })
    );
    // Closed: a position with extra fields is not one.
    assert!(
        serde_json::from_value::<UserPosition>(json!({ "field": "id", "id": id, "value": "x" }))
            .is_err()
    );
    for sort in [UserSort::Id, UserSort::FirstName, UserSort::LastName] {
        let position = UserPagination::position(&row, &sort);
        for other in [UserSort::Id, UserSort::FirstName, UserSort::LastName] {
            assert_eq!(
                UserPagination::position_matches(&position, &other),
                sort == other
            );
        }
    }
}

#[test]
fn sort_schema_is_the_closed_list_of_fields() {
    use wx_api::utoipa::PartialSchema;
    let schema = serde_json::to_value(UserSort::schema()).unwrap();
    assert_eq!(schema["enum"], json!(["id", "first_name", "last_name"]));
    assert!(schema.get("description").is_none());
}

#[cfg(feature = "mcp")]
#[test]
fn sort_is_a_tool_input_with_the_mcp_feature() {
    let schema = serde_json::to_value(wx_api::schemars::schema_for!(UserSort)).unwrap();
    assert_eq!(schema["enum"], json!(["id", "first_name", "last_name"]));
}

#[test]
fn cursors_continue_in_the_generated_order() {
    let signer = CursorSigner::from_key([9; 32]);
    let filters = UserFilters { first_name: None };
    let mut page = PageRequest::<UserSort>::first();
    page.limit = 1;
    page.sort = UserSort::FirstName;
    page.direction = SortDirection::Asc;
    let query = PageQuery::<UserPagination>::new(page.clone(), filters.clone(), &signer).unwrap();
    let first = query
        .into_page(vec![user(1, "Ada"), user(2, "Bob")], &signer)
        .unwrap();
    page.after = first.next_cursor;
    let next = UserListQuery::new(page.clone(), filters.clone(), &signer).unwrap();
    assert!(matches!(
        next.after,
        Some(UserPosition::FirstName { ref value, id }) if value == "Ada" && id == Uuid::from_u128(1)
    ));
    // The cursor is bound to its order.
    page.sort = UserSort::LastName;
    assert!(UserListQuery::new(page, filters, &signer).is_err());
}
