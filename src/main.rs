mod bootstrap;
mod modules;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    wx_api::run(bootstrap::build_app).await
}
