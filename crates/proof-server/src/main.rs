//! Standalone HTTP proof-server binary. Thin shell over
//! [`moonproof_server::run_server`] — every line of meaningful logic
//! lives in the library so the CLI's `moonproof prove serve` runs the
//! identical stack.

use moonproof_server::{run_server, ServerConfig, DEFAULT_PORT};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("info".parse()?))
        .init();

    let port = std::env::var("PORT")
        .ok()
        .map(|s| s.parse::<u16>())
        .transpose()?
        .unwrap_or(DEFAULT_PORT);

    let mut config = ServerConfig::default();
    config.addr = std::net::SocketAddr::from(([0, 0, 0, 0], port));
    run_server(config).await
}
