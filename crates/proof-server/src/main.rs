//! Standalone HTTP proof-server binary. Thin shell over
//! [`moonproof_server::run_server`] — every line of meaningful logic
//! lives in the library so the CLI's `moonproof prove serve` runs the
//! identical stack.

use clap::Parser;
use moonproof_server::{run_server, ServerConfig, DEFAULT_PORT};
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(version, about = "Midnight-compatible HTTP proof server")]
struct Args {
    /// Port to listen on, on every interface.
    #[arg(long, env = "PORT", default_value_t = DEFAULT_PORT)]
    port: u16,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("info".parse()?))
        .init();

    let config = ServerConfig {
        addr: std::net::SocketAddr::from(([0, 0, 0, 0], args.port)),
        ..ServerConfig::default()
    };
    run_server(config).await
}
