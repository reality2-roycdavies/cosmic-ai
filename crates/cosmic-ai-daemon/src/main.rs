use anyhow::Result;
use tracing::info;
use zbus::connection;

mod dbus_interface;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter("cosmic_ai=info")
        .init();

    info!("Starting cosmic-ai daemon");

    let interface = dbus_interface::CosmicAi::new().await?;

    let _conn = connection::Builder::session()?
        .name("org.cosmicai.Daemon")?
        .serve_at("/org/cosmicai/Daemon", interface)?
        .build()
        .await?;

    info!("D-Bus service registered: org.cosmicai.Daemon");

    // Run forever
    std::future::pending::<()>().await;
    Ok(())
}
