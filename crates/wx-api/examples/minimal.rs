use uuid::Uuid;
use wx_api::auth::{AuthIdentity, AuthenticatedUser, CurrentUser, UserResolver};
use wx_api::utoipa_axum::router::OpenApiRouter;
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

// `endpoint` documents the `bearerAuth` security that `CurrentUser` applies; `routes!` adds the
// `401`, `403`, `500` and `503` responses the core produces.
#[wx_api::endpoint]
#[utoipa::path(
    get,
    path = "/me",
    responses((status = 200, description = "User resolved by the application", body = String))
)]
async fn me(CurrentUser(user): CurrentUser<LocalUser>) -> String {
    format!("{} ({})", user.id, user.email)
}

/// Authentication only: no `DATABASE_URL` or `CURSOR_HMAC_KEY`.
async fn build_app(resources: Resources<(), (), Auth>) -> anyhow::Result<Application> {
    let auth = resources.auth_service(LocalResolver).await?;
    // `routes!` serves `me` at the method and path of its `#[utoipa::path]` and documents it.
    // wx-api adds `/health`, `/health/ready` and `/openapi.json`. `CurrentUser` takes the
    // authentication from the state: without `.with_state(auth)` it would not compile.
    let router = OpenApiRouter::new()
        .routes(wx_api::routes!(me))
        .with_state(auth);

    Ok(Application::from_router(wx_api::service_info!(), router))
}

#[tokio::main]
async fn main() -> Result<(), wx_api::Error> {
    wx_api::run(Components::new().auth(), build_app).await
}
