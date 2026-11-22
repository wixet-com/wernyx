use crate::modules::{
    products,
    products::infrastructure::PostgresProductRepository,
    users,
    users::infrastructure::{PostgresUserRepository, UserMetrics},
};
use wx_api::{Application, Resources};

pub async fn build_app(
    resources: Resources,
) -> anyhow::Result<Application<crate::modules::users::domain::model::AppUser>> {
    // `run` ya instaló el proveedor de métricas: los instrumentos se crean aquí, una vez.
    let user_metrics = UserMetrics::new(&wx_api::metrics::meter("users"));
    let user_repository = PostgresUserRepository::new(resources.pool.clone(), user_metrics);
    let auth = resources.auth_service(user_repository.clone()).await?;
    let (user_router, mut openapi) =
        users::router::router(user_repository, resources.cursor_signer.clone());
    let (product_router, product_api) = products::router::router(
        PostgresProductRepository::new(resources.pool),
        resources.cursor_signer,
    );
    openapi.merge(product_api);
    Ok(Application::new(
        user_router.merge(product_router),
        openapi,
        auth,
    ))
}
