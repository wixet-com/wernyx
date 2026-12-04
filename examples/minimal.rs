use utoipa::OpenApi;
use uuid::Uuid;
use wx_api::auth::{AuthIdentity, AuthenticatedUser, CurrentUser, UserResolver};
use wx_api::axum::{Router, routing::get};
use wx_api::http::{ApiErrorResponse, BearerAuth};
use wx_api::{
    Application,
    components::{Auth, Components, Resources},
};

#[derive(Clone)]
struct LocalUser {
    id: Uuid,
    email: String,
}

impl AuthenticatedUser for LocalUser {
    fn id(&self) -> Uuid {
        self.id
    }

    fn email(&self) -> &str {
        &self.email
    }
}

/// Replace this resolver with an application's real, atomic identity mapping.
/// Returning `None` rejects all identities; it deliberately does not invent a
/// local user or link accounts by email.
struct LocalResolver;

impl UserResolver for LocalResolver {
    type User = LocalUser;

    async fn resolve(&self, _identity: &AuthIdentity) -> anyhow::Result<Option<Self::User>> {
        Ok(None)
    }
}

#[utoipa::path(
    get,
    path = "/me",
    security(("bearerAuth" = [])),
    responses(
        (status = 200, description = "User resolved by the application", body = String),
        (status = 401, description = "Missing or invalid credential", body = ApiErrorResponse),
        (status = 403, description = "Local user not resolved", body = ApiErrorResponse),
        (status = 500, description = "Internal error", body = ApiErrorResponse),
        (status = 503, description = "Authentication unavailable", body = ApiErrorResponse)
    )
)]
async fn me(CurrentUser(user): CurrentUser<LocalUser>) -> String {
    format!("{} ({})", user.id, user.email)
}

#[derive(OpenApi)]
#[openapi(paths(me), modifiers(&BearerAuth))]
struct ExampleApi;

/// Authentication only: no `DATABASE_URL` or `CURSOR_HMAC_KEY`.
async fn build_app(resources: Resources<(), (), Auth>) -> anyhow::Result<Application> {
    let auth = resources.auth_service(LocalResolver).await?;
    // wx-api adds `/health`, `/health/ready` and `/openapi.json`. `CurrentUser` takes the
    // authentication from the state: without `.with_state(auth)` it would not compile.
    let router = Router::new().route("/me", get(me)).with_state(auth);
    let openapi = ExampleApi::openapi();

    Ok(Application::new(router, openapi))
}

#[tokio::main]
async fn main() -> Result<(), wx_api::Error> {
    wx_api::run(Components::new().auth(), build_app).await
}
