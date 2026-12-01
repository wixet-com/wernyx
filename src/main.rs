use wx_api::Components;

mod bootstrap;
mod modules;

#[tokio::main]
async fn main() -> Result<(), wx_api::Error> {
    // Cada declaración hace que `run` lea y valide su configuración del entorno antes de
    // llamar a `build_app`, que recibe los componentes ya construidos:
    // - `.database()`: `DATABASE_URL` (opcionales `DATABASE_POOL_MAX_SIZE` y
    //   `DATABASE_POOL_TIMEOUT_SECONDS`).
    // - `.cursors()`: `CURSOR_HMAC_KEY`.
    // - `.auth()`: `AUTH_PROVIDER` y las variables de ese provider.
    // - `.mcp()`: `MCP_RESOURCE_URL`, la URL pública exacta de `/mcp` (audiencia de los
    //   tokens OAuth del servidor MCP; distinta de `AUTH_AUDIENCE`).
    // Siempre: `LOG_FORMAT`, `RUST_LOG`, `WX_RUNTIME`, `PORT`, `REQUEST_TIMEOUT_SECONDS`,
    // `CORS_ALLOWED_ORIGINS` y `OTEL_*`. `.env` no se carga.
    //
    // Si un valor no viene del entorno (por ejemplo, un secreto de AWS Secrets Manager), usar
    // `.database_with(DatabaseConfig::new(url))` o `.cursors_with(CursorSigner::from_base64(..)?)`
    // en lugar de `std::env::set_var`. Ver «Configuración desde código» en
    // `wx_api::guides::components` y las variables en `wx_api::guides::configuration`.
    //
    // `RUST_LIB_BACKTRACE=1` añade a cada log «Error interno» dónde se creó el error.
    wx_api::run(
        Components::new().database().cursors().auth().mcp(),
        bootstrap::build_app,
    )
    .await
}
