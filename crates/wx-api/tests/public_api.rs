use axum::{Router, http::request::Parts, routing::get};
use tower::ServiceExt;
use uuid::Uuid;
use wx_api::auth::{
    AuthIdentity, AuthService, AuthenticatedUser, AuthenticationProvider, CurrentUser, UserResolver,
};
use wx_api::{Application, http::ApiError};

#[derive(Clone)]
struct ConsumerUser {
    id: Uuid,
    email: String,
}

impl AuthenticatedUser for ConsumerUser {
    fn id(&self) -> Uuid {
        self.id
    }

    fn email(&self) -> &str {
        &self.email
    }
}

struct TestProvider;

impl AuthenticationProvider for TestProvider {
    async fn authenticate(&self, _: &Parts) -> Result<Option<AuthIdentity>, ApiError> {
        Ok(Some(AuthIdentity {
            issuer: "test-issuer".into(),
            subject: "test-subject".into(),
            profile: None,
        }))
    }
}

struct TestResolver;

impl UserResolver for TestResolver {
    type User = ConsumerUser;

    async fn resolve(&self, _: &AuthIdentity) -> anyhow::Result<Option<Self::User>> {
        Ok(Some(ConsumerUser {
            id: Uuid::nil(),
            email: "test@example.test".into(),
        }))
    }
}

async fn protected(CurrentUser(user): CurrentUser<ConsumerUser>) -> String {
    format!("{}:{}", user.id, user.email)
}

#[tokio::test]
async fn public_api_composes_authentication_router_and_openapi() {
    let make_app = || {
        Application::new(
            Router::new().route("/protected", get(protected)),
            utoipa::openapi::OpenApi::new(
                utoipa::openapi::Info::new("consumer smoke test", "1"),
                utoipa::openapi::Paths::new(),
            ),
            AuthService::new(TestProvider, TestResolver),
        )
    };

    let response = make_app()
        .into_router()
        .oneshot(
            axum::http::Request::builder()
                .uri("/protected")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(
        body,
        format!("{}:test@example.test", Uuid::nil()).as_bytes()
    );

    let response = make_app()
        .into_router()
        .oneshot(
            axum::http::Request::builder()
                .uri("/openapi.json")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let document = serde_json::from_slice::<serde_json::Value>(&body).unwrap();
    assert_eq!(document["info"]["title"], "consumer smoke test");
    assert!(document["paths"].is_object());
}
