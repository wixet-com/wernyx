//! Piezas comunes de los ejemplos `better_auth` y `cognito`: usuario local, resolver en
//! memoria y `/me`. Lo que cambia entre emisores es solo la configuración.

use std::{collections::HashMap, sync::Mutex};

use serde::Serialize;
use utoipa::{OpenApi, ToSchema};
use uuid::Uuid;
use wx_api::auth::{AuthIdentity, AuthService, AuthenticatedUser, CurrentUser, UserResolver};
use wx_api::axum::{Json, Router, routing::get};
use wx_api::http::{ApiErrorResponse, BearerAuth};

#[derive(Clone)]
pub struct LocalUser {
    id: Uuid,
    name: String,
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

/// Usuarios en memoria, solo para el ejemplo: se pierden al parar y no se comparten entre
/// instancias. Una aplicación real guarda el vínculo en PostgreSQL con una restricción única
/// (issuer, subject) y da de alta en una sola sentencia, como el módulo `users` de la
/// aplicación de referencia.
#[derive(Default)]
pub struct InMemoryResolver {
    users: Mutex<HashMap<(String, String), LocalUser>>,
}

impl UserResolver for InMemoryResolver {
    type User = LocalUser;

    async fn resolve(&self, identity: &AuthIdentity) -> anyhow::Result<Option<LocalUser>> {
        let mut users = self.users.lock().expect("mutex de usuarios envenenado");
        let key = (identity.issuer.clone(), identity.subject.clone());
        if let Some(user) = users.get(&key) {
            return Ok(Some(user.clone()));
        }
        // Sin `name` y `email` no hay alta y `CurrentUser` responde 403. Nunca vincular por
        // email: el enlace es issuer + subject.
        let Some(profile) = &identity.profile else {
            return Ok(None);
        };
        let user = LocalUser {
            id: Uuid::now_v7(),
            name: profile.name.clone(),
            email: profile.email.clone(),
        };
        users.insert(key, user.clone());
        Ok(Some(user))
    }
}

#[derive(Serialize, ToSchema)]
struct Me {
    id: Uuid,
    name: String,
    email: String,
}

#[utoipa::path(
    get,
    path = "/me",
    security(("bearerAuth" = [])),
    responses(
        (status = 200, description = "Usuario local", body = Me),
        (status = 401, description = "Token ausente o inválido", body = ApiErrorResponse),
        (status = 403, description = "Identidad nueva sin perfil para darla de alta", body = ApiErrorResponse),
        (status = 500, description = "Error interno", body = ApiErrorResponse),
        (status = 503, description = "JWKS no disponible", body = ApiErrorResponse)
    )
)]
async fn me(CurrentUser(user): CurrentUser<LocalUser>) -> Json<Me> {
    Json(Me {
        id: user.id,
        name: user.name.clone(),
        email: user.email.clone(),
    })
}

#[derive(OpenApi)]
#[openapi(paths(me), modifiers(&BearerAuth))]
pub struct ExampleApi;

/// Router con `/me`; `CurrentUser` toma la autenticación del estado.
pub fn router(auth: AuthService<LocalUser>) -> Router {
    Router::new().route("/me", get(me)).with_state(auth)
}
