//! Shared pieces of the `better_auth` and `cognito` examples: local user, in-memory resolver
//! and `/me`. All that changes between issuers is the configuration.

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

/// In-memory users, for the example only: they are lost on shutdown and not shared between
/// instances. A real application stores the link in PostgreSQL with a unique constraint
/// (issuer, subject) and registers in a single statement, like the `users` module of the
/// reference application.
#[derive(Default)]
pub struct InMemoryResolver {
    users: Mutex<HashMap<(String, String), LocalUser>>,
}

impl UserResolver for InMemoryResolver {
    type User = LocalUser;

    async fn resolve(&self, identity: &AuthIdentity) -> anyhow::Result<Option<LocalUser>> {
        let mut users = self.users.lock().expect("users mutex poisoned");
        let key = (identity.issuer.clone(), identity.subject.clone());
        if let Some(user) = users.get(&key) {
            return Ok(Some(user.clone()));
        }
        // Without `name` and `email` there is no registration and `CurrentUser` responds 403.
        // Never link by email: the link is issuer + subject.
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
        (status = 200, description = "Local user", body = Me),
        (status = 401, description = "Missing or invalid token", body = ApiErrorResponse),
        (status = 403, description = "New identity without a profile to register it", body = ApiErrorResponse),
        (status = 500, description = "Internal error", body = ApiErrorResponse),
        (status = 503, description = "JWKS unavailable", body = ApiErrorResponse)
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

/// Router with `/me`; `CurrentUser` takes the authentication from the state.
pub fn router(auth: AuthService<LocalUser>) -> Router {
    Router::new().route("/me", get(me)).with_state(auth)
}
