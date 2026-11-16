mod bootstrap;
mod modules;
pub mod shared;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    #[cfg(not(feature = "runtime-lambda"))]
    let port = bootstrap::server::port_from_env()?;
    let database_url =
        std::env::var("DATABASE_URL").map_err(|_| anyhow::anyhow!("Falta DATABASE_URL"))?;
    let app = bootstrap::build_app(&database_url).await?;
    #[cfg(feature = "runtime-lambda")]
    {
        lambda_http::run(app)
            .await
            .map_err(anyhow::Error::from_boxed)?;
    }
    #[cfg(not(feature = "runtime-lambda"))]
    {
        let listener =
            tokio::net::TcpListener::bind((std::net::Ipv4Addr::UNSPECIFIED, port)).await?;
        axum::serve(listener, app).await?;
    }
    Ok(())
}
