use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;
use wx_api::axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, request::Parts},
};

use super::{
    domain::{
        model::{NewProduct, Product},
        repository::{ProductListQuery, ProductRepository},
    },
    router,
};
use crate::modules::users::domain::model::AppUser;
use wx_api::{
    auth::{AuthIdentity, AuthService, AuthenticationProvider, UserResolver},
    http::ApiError,
    pagination::{CursorSigner, SortDirection},
};

const USER_A: Uuid = Uuid::from_u128(11);
const USER_B: Uuid = Uuid::from_u128(22);

#[derive(Clone)]
struct FakeRepository(Arc<Mutex<Vec<Product>>>, Arc<Mutex<usize>>);

impl Default for FakeRepository {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(0)))
    }
}

impl ProductRepository for FakeRepository {
    async fn create(&self, user_id: Uuid, product: &NewProduct) -> anyhow::Result<Product> {
        let item = Product {
            id: Uuid::from_u128(self.0.lock().unwrap().len() as u128 + 100),
            user_id,
            name: product.name.clone(),
            description: product.description.clone(),
        };
        self.0.lock().unwrap().push(item.clone());
        Ok(item)
    }

    async fn list(&self, query: &ProductListQuery) -> anyhow::Result<Vec<Product>> {
        *self.1.lock().unwrap() += 1;
        let mut rows: Vec<_> = self
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|item| item.user_id == query.filters.user_id)
            .filter(|item| {
                query
                    .filters
                    .name
                    .as_ref()
                    .is_none_or(|name| item.name.to_lowercase().contains(&name.to_lowercase()))
            })
            .cloned()
            .collect();
        rows.sort_by(|a, b| {
            let ordering = match query.sort {
                super::domain::repository::ProductSort::Id => a.id.cmp(&b.id),
                super::domain::repository::ProductSort::Name => {
                    a.name.cmp(&b.name).then(a.id.cmp(&b.id))
                }
            };
            if query.direction == SortDirection::Desc {
                ordering.reverse()
            } else {
                ordering
            }
        });
        if let Some(after) = &query.after {
            rows.retain(|item| match (query.sort, query.direction, after) {
                (
                    super::domain::repository::ProductSort::Id,
                    SortDirection::Asc,
                    super::domain::repository::ProductPosition::Id { id },
                ) => item.id > *id,
                (
                    super::domain::repository::ProductSort::Id,
                    SortDirection::Desc,
                    super::domain::repository::ProductPosition::Id { id },
                ) => item.id < *id,
                (
                    super::domain::repository::ProductSort::Name,
                    SortDirection::Asc,
                    super::domain::repository::ProductPosition::Name { value, id },
                ) => (item.name.as_str(), item.id) > (value.as_str(), *id),
                (
                    super::domain::repository::ProductSort::Name,
                    SortDirection::Desc,
                    super::domain::repository::ProductPosition::Name { value, id },
                ) => (item.name.as_str(), item.id) < (value.as_str(), *id),
                _ => false,
            });
        }
        rows.truncate(query.fetch_limit() as usize);
        Ok(rows)
    }

    async fn delete(&self, user_id: Uuid, id: Uuid) -> anyhow::Result<bool> {
        let mut rows = self.0.lock().unwrap();
        let Some(index) = rows
            .iter()
            .position(|item| item.id == id && item.user_id == user_id)
        else {
            return Ok(false);
        };
        rows.remove(index);
        Ok(true)
    }
}

struct TestProvider;
impl AuthenticationProvider for TestProvider {
    async fn authenticate(&self, parts: &Parts) -> Result<Option<AuthIdentity>, ApiError> {
        let Some(value) = parts.headers.get("authorization") else {
            return Ok(None);
        };
        let subject = value
            .to_str()
            .unwrap_or_default()
            .strip_prefix("Bearer ")
            .unwrap_or_default();
        AuthIdentity::new("test", subject, None)
            .map(Some)
            .map_err(|_| ApiError::Unauthorized)
    }
}

struct TestResolver;
impl UserResolver for TestResolver {
    type User = AppUser;
    async fn resolve(&self, identity: &AuthIdentity) -> anyhow::Result<Option<AppUser>> {
        let id = match identity.subject.as_str() {
            "a" => USER_A,
            "b" => USER_B,
            _ => return Ok(None),
        };
        Ok(Some(AppUser {
            id,
            email: format!("{}@example.test", identity.subject),
            first_name: String::new(),
            last_name: String::new(),
        }))
    }
}

fn app() -> (wx_api::axum::Router, FakeRepository) {
    let repository = FakeRepository::default();
    let (router, _) = router::router(
        repository.clone(),
        CursorSigner::from_key([7; 32]),
        AuthService::new(TestProvider, TestResolver),
    );
    (router, repository)
}

async fn send(
    app: wx_api::axum::Router,
    method: &str,
    uri: &str,
    subject: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder().method(method).uri(uri);
    if let Some(subject) = subject {
        request = request.header("authorization", format!("Bearer {subject}"));
    }
    if body.is_some() {
        request = request.header("content-type", "application/json");
    }
    let response = app
        .oneshot(
            request
                .body(Body::from(
                    body.map_or_else(String::new, |value| value.to_string()),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, body)
}

#[tokio::test]
async fn product_routes_require_authentication_and_bind_create_to_current_user() {
    let (app, repository) = app();
    for (method, uri, body) in [
        ("GET", "/products", None),
        (
            "POST",
            "/products",
            Some(json!({"name":"n","description":"d"})),
        ),
        (
            "DELETE",
            "/products/00000000-0000-0000-0000-000000000064",
            None,
        ),
    ] {
        assert_eq!(
            send(app.clone(), method, uri, None, body).await.0,
            StatusCode::UNAUTHORIZED
        );
    }
    let (status, created) = send(
        app.clone(),
        "POST",
        "/products",
        Some("a"),
        Some(json!({"name":"  Keyboard  ","description":"  useful  "})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["user_id"], USER_A.to_string());
    assert_eq!(created["name"], "Keyboard");
    assert_eq!(created["description"], "useful");
    assert_eq!(repository.0.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn create_rejects_invalid_fields_and_forged_owner_or_id() {
    let (app, repository) = app();
    for body in [
        json!({"name":"  ","description":"d"}),
        json!({"name":"n\nx","description":"d"}),
        json!({"name":"n","description":"d","user_id":USER_B}),
        json!({"name":"n","description":"d","owner_id":USER_B}),
        json!({"name":"n","description":"d","id":USER_B}),
    ] {
        assert_eq!(
            send(app.clone(), "POST", "/products", Some("a"), Some(body))
                .await
                .0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    assert!(repository.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn listing_is_owner_scoped_and_cursor_is_bound_to_authenticated_owner() {
    let (app, _) = app();
    for (subject, name) in [("a", "Alpha"), ("a", "Alpine"), ("b", "Albatross")] {
        assert_eq!(
            send(
                app.clone(),
                "POST",
                "/products",
                Some(subject),
                Some(json!({"name":name,"description":"d"}))
            )
            .await
            .0,
            StatusCode::CREATED
        );
    }
    let (status, page) = send(
        app.clone(),
        "GET",
        "/products?limit=1&sort=name&direction=asc&name=al",
        Some("a"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["name"], "Alpha");
    assert_eq!(page["has_more"], true);
    let cursor = page["next_cursor"].as_str().unwrap();
    let (status, second) = send(
        app.clone(),
        "GET",
        &format!("/products?limit=1&sort=name&direction=asc&name=al&after={cursor}"),
        Some("a"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(second["items"][0]["name"], "Alpine");
    assert_eq!(
        send(
            app.clone(),
            "GET",
            &format!("/products?limit=1&sort=name&direction=asc&name=al&after={cursor}"),
            Some("b"),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(app.clone(), "GET", "/products?limit=0", Some("a"), None)
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        send(
            app,
            "GET",
            "/products?owner_id=00000000-0000-0000-0000-000000000001",
            Some("a"),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn delete_only_deletes_products_owned_by_current_user() {
    let (app, _) = app();
    let (_, created) = send(
        app.clone(),
        "POST",
        "/products",
        Some("a"),
        Some(json!({"name":"n","description":"d"})),
    )
    .await;
    let uri = format!("/products/{}", created["id"].as_str().unwrap());
    assert_eq!(
        send(app.clone(), "DELETE", &uri, Some("b"), None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(app.clone(), "DELETE", &uri, Some("a"), None).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        send(app, "DELETE", &uri, Some("a"), None).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn nested_listing_reuses_products_query_and_cursor() {
    let (app, _) = app();
    for (subject, name) in [("a", "Alpha"), ("a", "Alpine"), ("b", "Albatross")] {
        send(
            app.clone(),
            "POST",
            "/products",
            Some(subject),
            Some(json!({"name": name, "description": "Description"})),
        )
        .await;
    }
    let query = "limit=1&sort=name&direction=asc&name=al";
    let (flat_status, flat) = send(
        app.clone(),
        "GET",
        &format!("/products?{query}"),
        Some("a"),
        None,
    )
    .await;
    let (nested_status, nested) = send(
        app.clone(),
        "GET",
        &format!("/users/{USER_A}/products?{query}"),
        Some("a"),
        None,
    )
    .await;
    assert_eq!(flat_status, StatusCode::OK);
    assert_eq!(nested_status, StatusCode::OK);
    assert_eq!(nested, flat);
    let cursor = nested["next_cursor"].as_str().unwrap();
    let (status, next) = send(
        app,
        "GET",
        &format!("/users/{USER_A}/products?{query}&after={cursor}"),
        Some("a"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(next["items"][0]["name"], "Alpine");
    assert_eq!(next["items"][0]["user_id"], USER_A.to_string());
}

#[tokio::test]
async fn nested_listing_requires_the_authenticated_parent_and_valid_uuid() {
    let (app, _) = app();
    assert_eq!(
        send(
            app.clone(),
            "GET",
            &format!("/users/{USER_A}/products"),
            None,
            None
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    for id in [USER_B, Uuid::nil()] {
        let (status, error) = send(
            app.clone(),
            "GET",
            &format!("/users/{id}/products"),
            Some("a"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(error["code"], "not_found");
    }
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/users/not-a-uuid/products")
                .header("authorization", "Bearer a")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let (status, empty) = send(
        app,
        "GET",
        &format!("/users/{USER_A}/products"),
        Some("a"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(empty["items"], json!([]));
}

#[tokio::test]
async fn use_cases_are_transport_independent_and_nested_authorization_precedes_repository_access() {
    use super::{
        application::{ListProductsInput, UseCases},
        domain::repository::ProductSort,
    };
    use wx_api::application::ApplicationError;

    let repository = FakeRepository::default();
    let signer = CursorSigner::from_key([4; 32]);
    let cases = UseCases::new(repository.clone(), signer);
    let product = cases
        .create_product(
            USER_A,
            NewProduct {
                name: "Alpha".into(),
                description: "d".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(product.user_id, USER_A);
    let input = ListProductsInput {
        limit: 1,
        sort: ProductSort::Name,
        direction: SortDirection::Asc,
        name: Some("alp".into()),
        after: None,
    };
    let page = cases.list_products(USER_A, input.clone()).await.unwrap();
    assert_eq!(page.items.len(), 1);
    let before = *repository.1.lock().unwrap();
    assert!(matches!(
        cases
            .list_user_products(USER_A, USER_B, input.clone())
            .await,
        Err(ApplicationError::NotFound)
    ));
    assert_eq!(*repository.1.lock().unwrap(), before);
    assert_eq!(
        cases
            .list_user_products(USER_A, USER_A, input)
            .await
            .unwrap()
            .items
            .len(),
        1
    );
    assert!(matches!(
        cases
            .list_products(
                USER_A,
                ListProductsInput {
                    limit: 1,
                    sort: ProductSort::Name,
                    direction: SortDirection::Asc,
                    name: Some("alp".into()),
                    after: Some("invalid".into()),
                },
            )
            .await,
        Err(ApplicationError::InvalidCursor)
    ));
    assert!(matches!(
        cases.delete_product(USER_B, product.id).await,
        Err(ApplicationError::NotFound)
    ));
    cases.delete_product(USER_A, product.id).await.unwrap();
    assert!(matches!(
        cases.delete_product(USER_A, product.id).await,
        Err(ApplicationError::NotFound)
    ));
}

#[test]
fn openapi_declares_bearer_auth_and_expected_contracts() {
    let (_, openapi) = router::router(
        FakeRepository::default(),
        CursorSigner::from_key([7; 32]),
        wx_api::auth::testing::anonymous(),
    );
    let document = serde_json::to_value(openapi).unwrap();
    for path in ["/products", "/products/{id}", "/users/{id}/products"] {
        let operations = document["paths"][path].as_object().unwrap();
        for operation in operations.values() {
            assert_eq!(operation["security"][0]["bearerAuth"], json!([]));
            for status in ["401", "403", "500", "503"] {
                assert!(
                    operation["responses"][status].is_object(),
                    "{path} missing {status}"
                );
            }
        }
    }
    let nested = &document["paths"]["/users/{id}/products"]["get"];
    assert!(nested["responses"]["404"].is_object());
    assert!(
        nested["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .any(|parameter| parameter["name"] == "id" && parameter["in"] == "path")
    );
    assert_eq!(
        document["components"]["schemas"]["Product"]["properties"]["id"]["format"],
        "uuid"
    );
    assert!(
        document["paths"]["/products"]["get"]["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .all(|parameter| parameter["name"] != "user_id")
    );
}
