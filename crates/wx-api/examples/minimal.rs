use axum::{Router, routing::get};
use utoipa::OpenApi;
use uuid::Uuid;
use wx_api::auth::{AuthIdentity, AuthenticatedUser, CurrentUser, UserResolver};
use wx_api::http::{ApiErrorResponse, BearerAuth};
use wx_api::{Application, Resources};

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
        (status = 200, description = "Usuario resuelto por la aplicación", body = String),
        (status = 401, description = "Credencial ausente o inválida", body = ApiErrorResponse),
        (status = 403, description = "Usuario local no resuelto", body = ApiErrorResponse),
        (status = 500, description = "Error interno", body = ApiErrorResponse),
        (status = 503, description = "Autenticación no disponible", body = ApiErrorResponse)
    )
)]
async fn me(CurrentUser(user): CurrentUser<LocalUser>) -> String {
    format!("{} ({})", user.id, user.email)
}

#[derive(OpenApi)]
#[openapi(paths(me), modifiers(&BearerAuth))]
struct ExampleApi;

async fn build_app(resources: Resources) -> anyhow::Result<Application<LocalUser>> {
    let auth = resources.auth_service(LocalResolver).await?;
    // `/health`, `/health/ready` y `/openapi.json` los añade wx-api.
    let router = Router::new().route("/me", get(me));
    let openapi = ExampleApi::openapi();

    Ok(Application::new(router, openapi, auth))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    wx_api::run(build_app).await
}
