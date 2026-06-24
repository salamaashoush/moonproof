//! Moonproof HTTP wallet host, library form.
//!
//! Exposes a continuously-synced Midnight wallet over a JSON HTTP
//! API so web services (credential issuers, payment backends,
//! bots) can hold and spend funds without linking the wallet stack
//! into their own process. Both the standalone
//! `moonproof-wallet-server` binary and the `moonproof wallet serve`
//! CLI subcommand drive the same [`run_server`] entry point.
//!
//! ## Endpoints
//!
//! | Method | Path                | Description |
//! |--------|---------------------|-------------|
//! | GET    | `/health`           | Process liveness |
//! | GET    | `/ready`            | Sync-loop health; 503 while degraded |
//! | GET    | `/version`          | Crate version |
//! | GET    | `/v1/wallet`        | Addresses + verifying key |
//! | GET    | `/v1/balance`       | NIGHT / DUST / shielded balances + sync progress |
//! | GET    | `/v1/sync`          | Per-sub-wallet sync progress + host health |
//! | POST   | `/v1/sync/now`      | Schedule an immediate sync round |
//! | POST   | `/v1/transfer`      | `{to, amount, token?, wait?}` → submission event |
//! | POST   | `/v1/register-dust` | Register NIGHT UTXOs for dust generation |
//! | POST   | `/v1/tx/balance`    | `WalletProvider.balanceTx`: balance+seal a proven contract tx |
//! | POST   | `/v1/tx/submit`     | `MidnightProvider.submitTx`: submit a finalized tx |
//! | POST   | `/v1/sign`          | Off-chain signature over a payload |
//! | POST   | `/v1/verify`        | Verify an off-chain signature |
//!
//! Set an auth token ([`ServerConfig::auth_token`] /
//! `MOONPROOF_WALLET_SERVER_TOKEN`) to require
//! `Authorization: Bearer <token>` on every route.

#![recursion_limit = "512"]

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use axum::routing::{get, post};
use axum::Router;
use moonproof_wallet::session::WalletSession;
use tower_http::trace::TraceLayer;
use tracing::info;

pub mod handlers;
pub mod host;

pub use host::{HostPersistence, WalletHost};

/// Default port. One above the proof server's 6300 family, far from
/// the node (9944) and indexer (8088).
pub const DEFAULT_PORT: u16 = 6310;

/// Default interval between delta-sync rounds. Half a localdev block
/// time: fast enough that balances track the chain closely, cheap
/// because every round is a resume-from-watermark delta drain.
pub const DEFAULT_SYNC_INTERVAL: Duration = Duration::from_secs(3);

#[derive(Clone)]
pub struct AppState {
    pub host: Arc<WalletHost>,
    pub auth_token: Option<String>,
}

pub struct ServerConfig {
    /// Bind address. Defaults to `127.0.0.1:6310` — the wallet host
    /// can move funds, so it binds loopback unless explicitly told
    /// otherwise.
    pub addr: SocketAddr,
    /// Interval between background sync rounds.
    pub sync_interval: Duration,
    /// When set, every route requires `Authorization: Bearer <token>`.
    pub auth_token: Option<String>,
    /// Snapshot persistence; `None` keeps state in memory only
    /// (every restart replays from genesis).
    pub persistence: Option<HostPersistence>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            addr: SocketAddr::from(([127, 0, 0, 1], DEFAULT_PORT)),
            sync_interval: DEFAULT_SYNC_INTERVAL,
            auth_token: None,
            persistence: None,
        }
    }
}

/// Build the router. Public so tests can drive it without a socket.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(handlers::root))
        .route("/health", get(handlers::health))
        .route("/ready", get(handlers::ready))
        .route("/version", get(handlers::version))
        .route("/v1/wallet", get(handlers::wallet_info))
        .route("/v1/balance", get(handlers::balance))
        .route("/v1/sync", get(handlers::sync_status))
        .route("/v1/sync/now", post(handlers::sync_now))
        .route("/v1/transfer", post(handlers::transfer))
        .route("/v1/register-dust", post(handlers::register_dust))
        .route("/v1/tx/balance", post(handlers::balance_tx))
        .route("/v1/tx/submit", post(handlers::submit_tx))
        .route("/v1/sign", post(handlers::sign))
        .route("/v1/verify", post(handlers::verify))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            handlers::require_bearer,
        ))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// Bootstrap the host (restore/replay + initial sync), start the
/// perpetual sync loop, and serve until shutdown. Ctrl-C triggers a
/// graceful stop that checkpoints the final state.
pub async fn run_server(config: ServerConfig, session: WalletSession) -> Result<()> {
    let host = WalletHost::bootstrap(session, config.persistence, config.sync_interval)
        .await
        .context("bootstrapping wallet host")?;

    let sync_task = tokio::spawn(Arc::clone(&host).run_sync_loop());

    let state = AppState {
        host: Arc::clone(&host),
        auth_token: config.auth_token,
    };
    let app = router(state);
    let listener = tokio::net::TcpListener::bind(config.addr)
        .await
        .with_context(|| format!("bind {}", config.addr))?;
    info!("moonproof wallet server listening on {}", config.addr);

    let host_for_shutdown = Arc::clone(&host);
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            let _ = tokio::signal::ctrl_c().await;
            info!("shutting down: checkpointing wallet state");
            host_for_shutdown.shutdown().await;
        })
        .await
        .context("axum::serve loop")?;

    let _ = sync_task.await;
    Ok(())
}
