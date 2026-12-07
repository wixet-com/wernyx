// Like an application: Axum, utoipa and uuid from the `wx_api` re-exports.
use tower::ServiceExt;
use wx_api::auth::{
    AuthIdentity, AuthService, AuthenticatedUser, AuthenticationProvider, CurrentUser, UserResolver,
};
use wx_api::axum::{Router, http::request::Parts, routing::get};
use wx_api::uuid::Uuid;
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
        Ok(Some(
            AuthIdentity::new("test-issuer", "test-subject", None).unwrap(),
        ))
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
            wx_api::ServiceInfo::new("consumer smoke test", "1"),
            Router::new()
                .route("/protected", get(protected))
                .with_state(AuthService::new(TestProvider, TestResolver)),
            wx_api::utoipa::openapi::OpenApi::new(
                // Replaced by the service info.
                wx_api::utoipa::openapi::Info::new("utoipa-axum", "0.3.0"),
                wx_api::utoipa::openapi::Paths::new(),
            ),
        )
    };

    let response = make_app()
        .into_router()
        .oneshot(
            wx_api::axum::http::Request::builder()
                .uri("/protected")
                .body(wx_api::axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), wx_api::axum::http::StatusCode::OK);
    let body = wx_api::axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(
        body,
        format!("{}:test@example.test", Uuid::nil()).as_bytes()
    );

    let response = make_app()
        .into_router()
        .oneshot(
            wx_api::axum::http::Request::builder()
                .uri("/openapi.json")
                .body(wx_api::axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), wx_api::axum::http::StatusCode::OK);
    let body = wx_api::axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let document = serde_json::from_slice::<serde_json::Value>(&body).unwrap();
    assert_eq!(document["info"]["title"], "consumer smoke test");
    assert!(document["paths"].is_object());
}

/// Configuration from code and tracing layers compose with any declaration; `run` is not
/// executed.
#[test]
fn components_accept_code_configuration_and_tracing_layers() {
    use std::time::Duration;
    use wx_api::{
        Components,
        components::{Cursors, Database},
        database::DatabaseConfig,
        pagination::CursorSigner,
        tracing_subscriber::{Layer, filter::LevelFilter, layer::Identity},
    };

    let _components: Components<Database, Cursors, ()> = Components::new()
        .tracing_layer(Identity::new().with_filter(LevelFilter::ERROR))
        .database_with(
            DatabaseConfig::new("postgres://api@localhost/app")
                .max_connections(4)
                .pool_timeout(Duration::from_secs(2)),
        )
        .cursors_with(CursorSigner::from_key([1; 32]))
        .tracing_layer(Identity::new());
}

#[test]
fn library_errors_are_typed_and_application_errors_travel_as_anyhow() {
    use wx_api::{ConfigError, Error, database::is_unavailable, pagination::CursorSigner};

    let error: ConfigError = CursorSigner::from_base64("short-key").unwrap_err();
    assert_eq!(error.setting(), Some("CURSOR_HMAC_KEY"));
    assert!(!error.to_string().contains("short-key"));
    assert!(matches!(Error::from(error), Error::Configuration(_)));

    // The application's technical errors use the re-exported `anyhow`.
    let application: wx_api::anyhow::Error = wx_api::anyhow::anyhow!("secret not found");
    assert!(!is_unavailable(&application));
    let error = Error::Application(application);
    assert!(format!("{error:?}").contains("secret not found"));
}
