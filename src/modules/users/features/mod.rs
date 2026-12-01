pub mod create_user;
pub mod delete_me;
pub mod delete_user;
pub mod get_user;
pub mod list_users;
pub mod me;
pub mod whoami;

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use serde_json::{Value, json};
    use tower::ServiceExt;
    use uuid::Uuid;
    use wx_api::axum::{
        body::{Body, to_bytes},
        http::{Method, Request, StatusCode},
        response::Response,
    };

    const USER_ID: Uuid = Uuid::from_u128(0x019535d9_3df7_79fb_b466_fa907fa17f9e);
    const USER_PATH: &str = "/users/019535d9-3df7-79fb-b466-fa907fa17f9e";
    const MISSING_USER_PATH: &str = "/users/019535d9-3df7-79fb-b466-fa907fa17f9f";
    /// Usuario con productos: el repositorio simula la FK `ON DELETE RESTRICT`.
    const OWNER_ID: Uuid = Uuid::from_u128(0x019535d9_3df7_79fb_b466_fa907fa17fa0);
    const OWNER_PATH: &str = "/users/019535d9-3df7-79fb-b466-fa907fa17fa0";

    use crate::modules::users::{
        domain::{
            model::{NewUser, User, UserRecord},
            repository::{UserDeletion, UserListQuery, UserRepository},
        },
        router,
    };

    #[derive(Clone, Default)]
    struct FakeRepository {
        created: Arc<Mutex<Vec<(String, String)>>>,
        requested_ids: Arc<Mutex<Vec<Uuid>>>,
        delete_requests: Arc<Mutex<Vec<Uuid>>>,
        deleted_ids: Arc<Mutex<Vec<Uuid>>>,
        deleted_accounts: Arc<Mutex<Vec<Uuid>>>,
        list_queries: Arc<Mutex<Vec<UserListQuery>>>,
        list_rows: Arc<Mutex<Option<Vec<UserRecord>>>>,
        fail: bool,
    }

    impl UserRepository for FakeRepository {
        async fn delete(&self, id: Uuid) -> anyhow::Result<UserDeletion> {
            self.delete_requests.lock().unwrap().push(id);
            anyhow::ensure!(!self.fail, "Repositorio no disponible");
            if id == OWNER_ID {
                return Ok(UserDeletion::HasProducts);
            }
            let mut deleted = self.deleted_ids.lock().unwrap();
            if id != USER_ID || deleted.contains(&id) {
                return Ok(UserDeletion::NotFound);
            }
            deleted.push(id);
            Ok(UserDeletion::Deleted)
        }

        async fn delete_account(&self, id: Uuid) -> anyhow::Result<bool> {
            anyhow::ensure!(!self.fail, "Repositorio no disponible");
            let mut deleted = self.deleted_accounts.lock().unwrap();
            if id != USER_ID || deleted.contains(&id) {
                return Ok(false);
            }
            deleted.push(id);
            Ok(true)
        }

        async fn find_by_id(&self, id: Uuid) -> anyhow::Result<Option<User>> {
            self.requested_ids.lock().unwrap().push(id);
            anyhow::ensure!(!self.fail, "Repositorio no disponible");
            Ok((id == USER_ID).then(|| User {
                id: USER_ID,
                name: "Ana García".into(),
            }))
        }

        async fn list(&self, query: &UserListQuery) -> anyhow::Result<Vec<UserRecord>> {
            self.list_queries.lock().unwrap().push(query.clone());
            anyhow::ensure!(!self.fail, "Repositorio no disponible");
            if let Some(rows) = &*self.list_rows.lock().unwrap() {
                return Ok(rows.clone());
            }
            Ok(vec![UserRecord {
                id: USER_ID,
                first_name: "pepe".into(),
                last_name: "lolo".into(),
            }])
        }

        async fn create(&self, user: &NewUser) -> anyhow::Result<()> {
            anyhow::ensure!(!self.fail, "Repositorio no disponible");
            self.created
                .lock()
                .unwrap()
                .push((user.first_name.clone(), user.last_name.clone()));
            Ok(())
        }
    }

    async fn send(
        repository: &FakeRepository,
        method: Method,
        uri: &str,
        body: Option<Value>,
    ) -> Response {
        let (app, _) = router::router(
            repository.clone(),
            wx_api::pagination::CursorSigner::from_key([7; 32]),
            wx_api::auth::testing::anonymous(),
        );
        let mut request = Request::builder().method(method).uri(uri);
        let body = match body {
            Some(value) => {
                request = request.header("content-type", "application/json");
                Body::from(value.to_string())
            }
            None => Body::empty(),
        };
        app.oneshot(request.body(body).unwrap()).await.unwrap()
    }

    /// Router con autenticación simulada: `authenticated` decide si hay identidad.
    async fn send_as(repository: &FakeRepository, authenticated: bool, method: Method) -> Response {
        use crate::modules::users::domain::model::AppUser;
        use wx_api::auth::testing;

        let auth = if authenticated {
            testing::authenticated(AppUser {
                id: USER_ID,
                email: "ana@example.test".into(),
                first_name: "Ana".into(),
                last_name: "".into(),
            })
        } else {
            testing::anonymous()
        };
        let (app, _) = router::router(
            repository.clone(),
            wx_api::pagination::CursorSigner::from_key([7; 32]),
            auth,
        );
        app.oneshot(
            Request::builder()
                .method(method)
                .uri("/me")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn delete_me_removes_authenticated_account_only() {
        let repository = FakeRepository::default();
        let response = send_as(&repository, false, Method::DELETE).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert!(repository.deleted_accounts.lock().unwrap().is_empty());

        let response = send_as(&repository, true, Method::DELETE).await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert!(
            to_bytes(response.into_body(), 1024)
                .await
                .unwrap()
                .is_empty()
        );
        // El propietario sale del usuario hidratado, no de la petición.
        assert_eq!(*repository.deleted_accounts.lock().unwrap(), vec![USER_ID]);
        assert!(repository.deleted_ids.lock().unwrap().is_empty());

        let response = send_as(&repository, true, Method::DELETE).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(response_json(response).await["code"], "not_found");
    }

    #[tokio::test]
    async fn delete_me_hides_repository_errors() {
        let repository = FakeRepository {
            fail: true,
            ..Default::default()
        };
        let response = send_as(&repository, true, Method::DELETE).await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = response_json(response).await;
        assert_eq!(body["code"], "internal_error");
        assert!(!body.to_string().contains("Repositorio no disponible"));
    }

    fn mcp_client() -> wx_api::mcp::testing::McpTestClient {
        use crate::modules::users::{domain::model::AppUser, mcp};

        wx_api::mcp::testing::McpTestClient::authenticated(
            AppUser {
                id: USER_ID,
                email: "ana@example.test".into(),
                first_name: "Ana".into(),
                last_name: "".into(),
            },
            mcp::tools(
                FakeRepository::default(),
                wx_api::pagination::CursorSigner::from_key([7; 32]),
            ),
        )
    }

    #[tokio::test]
    async fn mcp_whoami_returns_the_user_of_the_token() {
        let client = mcp_client();
        let tools = client.list_tools().await;
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], "whoami");
        assert_eq!(tools[0]["annotations"]["readOnlyHint"], true);
        assert_eq!(
            tools[0]["outputSchema"]["required"],
            json!(["id", "email", "first_name", "last_name"])
        );

        let output = client.call_tool("whoami", json!({})).await;
        assert!(!output.is_error);
        assert_eq!(
            output.content,
            json!({
                "id": USER_ID,
                "email": "ana@example.test",
                "first_name": "Ana",
                "last_name": "",
            })
        );
    }

    #[tokio::test]
    async fn mcp_whoami_cannot_ask_for_another_user() {
        let output = mcp_client()
            .call_tool("whoami", json!({ "id": MISSING_USER_PATH }))
            .await;
        assert!(output.is_error);
        assert_eq!(output.content["code"], "invalid_arguments");
    }

    async fn response_json(response: Response) -> Value {
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn get_loads_requested_user() {
        let repository = FakeRepository::default();
        let response = send(&repository, Method::GET, USER_PATH, None).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response_json(response).await,
            json!({"id": USER_ID, "name": "Ana García"})
        );
        assert_eq!(*repository.requested_ids.lock().unwrap(), vec![USER_ID]);
    }

    #[tokio::test]
    async fn get_returns_not_found_for_missing_user() {
        let response = send(
            &FakeRepository::default(),
            Method::GET,
            MISSING_USER_PATH,
            None,
        )
        .await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(response_json(response).await["code"], "not_found");
    }

    #[tokio::test]
    async fn delete_removes_requested_user_and_returns_no_content() {
        let repository = FakeRepository::default();
        let response = send(&repository, Method::DELETE, USER_PATH, None).await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert!(
            to_bytes(response.into_body(), 1024)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(*repository.deleted_ids.lock().unwrap(), vec![USER_ID]);
        assert_eq!(
            send(&repository, Method::DELETE, USER_PATH, None)
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn delete_user_with_products_returns_conflict() {
        let repository = FakeRepository::default();
        let response = send(&repository, Method::DELETE, OWNER_PATH, None).await;
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = response_json(response).await;
        assert_eq!(body["code"], "user_has_products");
        assert!(body["message"].is_string());
        assert!(body.get("errors").is_none());
        assert!(repository.deleted_ids.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn valid_uuid_ids_reach_repository() {
        let repository = FakeRepository::default();
        let ids = [Uuid::nil(), Uuid::from_u128(u128::MAX)];
        for id in ids {
            for method in [Method::GET, Method::DELETE] {
                let response = send(&repository, method, &format!("/users/{id}"), None).await;
                assert_eq!(response.status(), StatusCode::NOT_FOUND);
            }
        }
        assert_eq!(*repository.requested_ids.lock().unwrap(), ids);
        assert_eq!(*repository.delete_requests.lock().unwrap(), ids);
    }

    #[tokio::test]
    async fn invalid_ids_are_rejected_before_repository_access() {
        let repository = FakeRepository::default();
        for method in [Method::GET, Method::DELETE] {
            for id in [
                "0",
                "-1",
                "42",
                "abc",
                "019535d9-3df7-79fb-b466-fa907fa17f9z",
            ] {
                assert_eq!(
                    send(&repository, method.clone(), &format!("/users/{id}"), None)
                        .await
                        .status(),
                    StatusCode::BAD_REQUEST
                );
            }
        }
        assert!(repository.requested_ids.lock().unwrap().is_empty());
        assert!(repository.delete_requests.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn list_returns_repository_records() {
        let response = send(&FakeRepository::default(), Method::GET, "/users", None).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response_json(response).await,
            json!({"items": [{"id": USER_ID, "first_name": "pepe", "last_name": "lolo"}], "next_cursor": null, "has_more": false})
        );
    }

    #[tokio::test]
    async fn list_applies_defaults_and_normalizes_optional_filters() {
        use crate::modules::users::domain::repository::UserSort;
        use wx_api::pagination::SortDirection;
        let repository = FakeRepository::default();
        let response = send(
            &repository,
            Method::GET,
            "/users?first_name=%20Ana%20&last_name=%20%20",
            None,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let queries = repository.list_queries.lock().unwrap();
        let query = &queries[0];
        assert_eq!(query.limit, 20);
        assert_eq!(query.sort, UserSort::Id);
        assert_eq!(query.direction, SortDirection::Desc);
        assert_eq!(query.filters.first_name.as_deref(), Some("Ana"));
        assert!(query.filters.last_name.is_none());
        assert!(query.after.is_none());
    }

    #[tokio::test]
    async fn list_validates_query_before_repository_access() {
        let repository = FakeRepository::default();
        for (query, status) in [
            ("limit=0", StatusCode::UNPROCESSABLE_ENTITY),
            ("limit=101", StatusCode::UNPROCESSABLE_ENTITY),
            ("limit=abc", StatusCode::BAD_REQUEST),
            ("sort=password", StatusCode::BAD_REQUEST),
            ("sort=id%3BDROP%20TABLE%20users", StatusCode::BAD_REQUEST),
            ("password=secret", StatusCode::BAD_REQUEST),
            ("direction=sideways", StatusCode::BAD_REQUEST),
            ("unknown=value", StatusCode::BAD_REQUEST),
            ("after=", StatusCode::UNPROCESSABLE_ENTITY),
            ("after=invalid!", StatusCode::BAD_REQUEST),
        ] {
            assert_eq!(
                send(&repository, Method::GET, &format!("/users?{query}"), None)
                    .await
                    .status(),
                status,
                "{query}"
            );
        }
        for query in [
            format!("first_name={}", "a".repeat(101)),
            "first_name=An".to_owned(),
            "last_name=%20Lu%20".to_owned(),
            format!("after={}", "a".repeat(4097)),
        ] {
            assert_eq!(
                send(&repository, Method::GET, &format!("/users?{query}"), None)
                    .await
                    .status(),
                StatusCode::UNPROCESSABLE_ENTITY
            );
        }
        assert!(repository.list_queries.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn list_cursor_uses_last_returned_row_and_is_bound_to_query() {
        use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
        let repository = FakeRepository::default();
        *repository.list_rows.lock().unwrap() = Some(
            (1..=3)
                .map(|id| UserRecord {
                    id: Uuid::from_u128(id),
                    first_name: "Ana".into(),
                    last_name: format!("Surname{id}"),
                })
                .collect(),
        );
        let query = "limit=2&sort=last_name&direction=asc&first_name=%20Ana%20";
        let response = send(&repository, Method::GET, &format!("/users?{query}"), None).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = response_json(response).await;
        assert_eq!(body["items"].as_array().unwrap().len(), 2);
        assert_eq!(body["has_more"], true);
        let token = body["next_cursor"].as_str().unwrap();
        let parts: Vec<_> = token.split('.').collect();
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0], "v1");
        let payload: Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
        assert_eq!(payload["position"]["id"], Uuid::from_u128(2).to_string());
        assert_eq!(payload["position"]["value"], "Surname2");
        assert_eq!(payload["filters"]["first_name"], "Ana");
        // Cambiar el tamaño de página está permitido; el orden y los filtros no.
        let response = send(
            &repository,
            Method::GET,
            &format!("/users?limit=1&sort=last_name&direction=asc&first_name=Ana&after={token}"),
            None,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let calls = repository.list_queries.lock().unwrap().len();
        for changed in [
            "sort=id&direction=asc&first_name=Ana",
            "sort=last_name&direction=desc&first_name=Ana",
            "sort=last_name&direction=asc&first_name=Luis",
            "sort=last_name&direction=asc&first_name=Ana&last_name=Xyz",
        ] {
            let response = send(
                &repository,
                Method::GET,
                &format!("/users?{changed}&after={token}"),
                None,
            )
            .await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            assert_eq!(response_json(response).await["code"], "invalid_cursor");
        }
        for altered in [
            {
                let mut p = payload.clone();
                p["version"] = json!(2);
                p
            },
            {
                let mut p = payload.clone();
                p["position"]["field"] = json!("first_name");
                p
            },
            {
                let mut p = payload.clone();
                p["position"]["value"] = json!("");
                p
            },
        ] {
            // Modificar el payload sin una nueva firma debe fallar antes del repositorio.
            let token = format!(
                "{}.{}.{}",
                parts[0],
                URL_SAFE_NO_PAD.encode(serde_json::to_vec(&altered).unwrap()),
                parts[2]
            );
            assert_eq!(
                send(
                    &repository,
                    Method::GET,
                    &format!("/users?{query}&after={token}"),
                    None
                )
                .await
                .status(),
                StatusCode::BAD_REQUEST
            );
        }
        assert_eq!(repository.list_queries.lock().unwrap().len(), calls);
        // Ni el formato anterior sin firma ni una clave de otra instancia son válidos.
        assert_eq!(
            send(
                &repository,
                Method::GET,
                &format!("/users?{query}&after={}", parts[1]),
                None
            )
            .await
            .status(),
            StatusCode::BAD_REQUEST
        );
        let (other_app, _) = router::router(
            repository.clone(),
            wx_api::pagination::CursorSigner::from_key([8; 32]),
            wx_api::auth::testing::anonymous(),
        );
        let response = other_app
            .oneshot(
                Request::builder()
                    .uri(format!("/users?{query}&after={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(response_json(response).await["code"], "invalid_cursor");
        assert_eq!(repository.list_queries.lock().unwrap().len(), calls);
    }

    #[tokio::test]
    async fn list_empty_and_exact_limit_pages_have_no_continuation() {
        let repository = FakeRepository::default();
        for count in [0, 2] {
            *repository.list_rows.lock().unwrap() = Some(
                (0..count)
                    .map(|id| UserRecord {
                        id: Uuid::from_u128(id),
                        first_name: "Ana".into(),
                        last_name: "García".into(),
                    })
                    .collect(),
            );
            let body =
                response_json(send(&repository, Method::GET, "/users?limit=2", None).await).await;
            assert_eq!(body["items"].as_array().unwrap().len(), count as usize);
            assert_eq!(body["has_more"], false);
            assert!(body["next_cursor"].is_null());
        }
    }

    #[tokio::test]
    async fn create_uses_normalized_request_values() {
        let repository = FakeRepository::default();
        let response = send(
            &repository,
            Method::POST,
            "/users",
            Some(json!({"first_name": " Ana ", "last_name": " García "})),
        )
        .await;
        assert_eq!(response.status(), StatusCode::CREATED);
        assert_eq!(
            *repository.created.lock().unwrap(),
            vec![("Ana".into(), "García".into())]
        );
    }

    #[tokio::test]
    async fn invalid_names_are_rejected_before_persistence() {
        let repository = FakeRepository::default();
        let too_long = "á".repeat(101);
        for (first_name, last_name, field) in [
            ("", "García", "first_name"),
            (" \t\n", "García", "first_name"),
            ("Ana", "", "last_name"),
            (too_long.as_str(), "García", "first_name"),
            ("Ana", too_long.as_str(), "last_name"),
        ] {
            let response = send(
                &repository,
                Method::POST,
                "/users",
                Some(json!({"first_name": first_name, "last_name": last_name})),
            )
            .await;
            assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
            let body = response_json(response).await;
            assert_eq!(body["code"], "validation_error");
            assert_eq!(body["errors"][field][0]["code"], "length");
        }
        assert!(repository.created.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn maximum_length_is_checked_after_trim_and_counts_characters() {
        let repository = FakeRepository::default();
        let name = "á".repeat(100);
        let response = send(
            &repository,
            Method::POST,
            "/users",
            Some(json!({"first_name": format!(" {name} "), "last_name": &name})),
        )
        .await;
        assert_eq!(response.status(), StatusCode::CREATED);
        assert_eq!(
            *repository.created.lock().unwrap(),
            vec![(name.clone(), name)]
        );
    }

    #[tokio::test]
    async fn missing_or_wrongly_typed_names_are_rejected() {
        let repository = FakeRepository::default();
        for value in [
            json!({"first_name": "Ana"}),
            json!({"first_name": 1, "last_name": "García"}),
            json!({"first_name": "Ana", "last_name": null}),
        ] {
            assert_eq!(
                send(&repository, Method::POST, "/users", Some(value))
                    .await
                    .status(),
                StatusCode::UNPROCESSABLE_ENTITY
            );
        }
        assert!(repository.created.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn json_extractor_preserves_format_and_content_type_errors() {
        let repository = FakeRepository::default();
        let (app, _) = router::router(
            repository.clone(),
            wx_api::pagination::CursorSigner::from_key([7; 32]),
            wx_api::auth::testing::anonymous(),
        );
        let malformed = Request::builder()
            .method(Method::POST)
            .uri("/users")
            .header("content-type", "application/json")
            .body(Body::from("{"))
            .unwrap();
        assert_eq!(
            app.oneshot(malformed).await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            send(&repository, Method::POST, "/users", None)
                .await
                .status(),
            StatusCode::UNSUPPORTED_MEDIA_TYPE
        );
        assert!(repository.created.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn repository_errors_return_internal_server_error() {
        let repository = FakeRepository {
            fail: true,
            ..Default::default()
        };
        for (method, uri, body) in [
            (Method::GET, USER_PATH, None),
            (Method::DELETE, USER_PATH, None),
            (Method::GET, "/users", None),
            (
                Method::POST,
                "/users",
                Some(json!({"first_name": "Ana", "last_name": "García"})),
            ),
        ] {
            let response = send(&repository, method, uri, body).await;
            assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
            let body = response_json(response).await;
            assert_eq!(body["code"], "internal_error");
            assert!(body.get("errors").is_none());
            assert!(!body.to_string().contains("Repositorio no disponible"));
        }
    }

    #[tokio::test]
    async fn use_cases_are_transport_independent_and_map_repository_and_not_found_errors() {
        use crate::modules::users::{
            application::{ListUsersInput, UseCases},
            domain::repository::{UserFilters, UserSort},
        };
        use wx_api::{
            application::ApplicationError,
            pagination::{CursorSigner, SortDirection},
        };

        let repository = FakeRepository::default();
        let created = NewUser {
            first_name: "Ada".into(),
            last_name: "Lovelace".into(),
        };
        let cases = UseCases::new(repository.clone(), CursorSigner::from_key([3; 32]));
        cases.create_user(created).await.unwrap();
        assert_eq!(repository.created.lock().unwrap().len(), 1);
        assert_eq!(cases.get_user(USER_ID).await.unwrap().id, USER_ID);
        assert!(matches!(
            cases.get_user(Uuid::nil()).await,
            Err(ApplicationError::NotFound)
        ));
        cases.delete_user(USER_ID).await.unwrap();
        assert!(matches!(
            cases.delete_user(USER_ID).await,
            Err(ApplicationError::NotFound)
        ));
        assert!(matches!(
            cases.delete_user(OWNER_ID).await,
            Err(ApplicationError::Conflict {
                code: "user_has_products",
                ..
            })
        ));
        cases.delete_account(USER_ID).await.unwrap();
        assert_eq!(*repository.deleted_accounts.lock().unwrap(), vec![USER_ID]);
        assert!(matches!(
            cases.delete_account(USER_ID).await,
            Err(ApplicationError::NotFound)
        ));

        let page = cases
            .list_users(ListUsersInput {
                limit: 20,
                sort: UserSort::Id,
                direction: SortDirection::Desc,
                filters: UserFilters {
                    first_name: None,
                    last_name: None,
                },
                after: None,
            })
            .await
            .unwrap();
        assert_eq!(page.items.len(), 1);

        let failed = FakeRepository {
            fail: true,
            ..Default::default()
        };
        match UseCases::new(failed, CursorSigner::from_key([3; 32]))
            .get_user(USER_ID)
            .await
            .unwrap_err()
        {
            ApplicationError::Internal(error) => {
                assert!(error.to_string().contains("Repositorio no disponible"))
            }
            error => panic!("expected internal application error, got {error:?}"),
        }
        assert_eq!(
            cases
                .me(crate::modules::users::domain::model::AppUser {
                    id: USER_ID,
                    email: "a@example.test".into(),
                    first_name: "Ada".into(),
                    last_name: "".into(),
                })
                .id,
            USER_ID
        );
    }
}
