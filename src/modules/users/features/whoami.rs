//! Tool MCP `whoami`: el usuario local del token, como `GET /me`.

use std::sync::Arc;

use wx_api::{application::ApplicationError, mcp::NoInput};

use super::super::{
    application::UseCases,
    domain::{model::AppUser, repository::UserRepository},
};

/// El usuario llega de la autorización de `wx_api::mcp`, nunca de los argumentos.
pub async fn tool<R: UserRepository>(
    use_cases: UseCases<R>,
    user: Arc<AppUser>,
    _input: NoInput,
) -> Result<AppUser, ApplicationError> {
    Ok(use_cases.me((*user).clone()))
}
