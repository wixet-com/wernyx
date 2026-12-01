use crate::modules::{
    products,
    products::infrastructure::PostgresProductRepository,
    users,
    users::infrastructure::{PostgresUserRepository, UserMetrics},
};
use wx_api::{
    Application,
    components::{Auth, Cursors, Database, Mcp, Resources},
};

/// Componentes que declara `main`: la firma de `build_app` debe coincidir.
pub type AppResources = Resources<Database, Cursors, Auth, Mcp>;

pub async fn build_app(resources: AppResources) -> anyhow::Result<Application> {
    let pool = resources.pool();
    let signer = resources.cursor_signer();
    // `run` ya instaló el proveedor de métricas: los instrumentos se crean aquí, una vez.
    let user_metrics = UserMetrics::new(&wx_api::metrics::meter("users"));
    let user_repository = PostgresUserRepository::new(pool.clone(), user_metrics);
    let auth = resources.auth_service(user_repository.clone()).await?;
    // MCP usa el mismo resolver: el `sub` del token es el mismo usuario local que en la API.
    let tools = users::mcp::tools(user_repository.clone(), signer.clone());
    let mcp = resources
        .mcp(user_repository.clone(), tools)
        .await?
        .named(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
    let (user_router, mut openapi) =
        users::router::router(user_repository, signer.clone(), auth.clone());
    let (product_router, product_api) =
        products::router::router(PostgresProductRepository::new(pool), signer, auth);
    openapi.merge(product_api);
    Ok(Application::new(user_router.merge(product_router), openapi).with_mcp(mcp))
}
