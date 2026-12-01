//! Tools MCP del módulo: compone las de `features/` como `router.rs` compone los handlers.

use wx_api::{
    mcp::{Tool, Tools},
    pagination::CursorSigner,
};

use super::{
    application::UseCases,
    domain::{model::AppUser, repository::UserRepository},
    features,
};

pub fn tools<R: UserRepository>(repository: R, signer: CursorSigner) -> Tools<AppUser> {
    let use_cases = UseCases::new(repository, signer);
    Tools::new().tool(
        Tool::read_only(
            "whoami",
            "Devuelve el usuario autenticado en esta aplicación: id, email y nombre.",
            use_cases,
            features::whoami::tool::<R>,
        )
        .title("Quién soy"),
    )
}
