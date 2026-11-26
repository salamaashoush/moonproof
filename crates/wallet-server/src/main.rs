//! Standalone wallet-server binary for headless/container use (e.g.
//! as a sidecar next to a web service).
//!
//! Configuration is environment-driven:
//!
//! - `MOONPROOF_KEYSTORE_PATH` — path to a moonproof keystore JSON (required)
//! - `MOONPROOF_WALLET_PASSWORD` — keystore password (required)
//! - `MOONPROOF_NETWORK` — preset name (`localdev` | `preview` | `preprod` | `mainnet`),
//!   or set `MOONPROOF_NODE_WS` + `MOONPROOF_INDEXER_HTTP` (+ optional
//!   `MOONPROOF_CHAIN_KIND`) for a custom network
//! - `MOONPROOF_WALLET_SERVER_ADDR` — bind address (default `127.0.0.1:6310`)
//! - `MOONPROOF_WALLET_SERVER_TOKEN` — bearer token required on every route (optional)
//! - `MOONPROOF_WALLET_DB` — snapshot redb path (default
//!   `<keystore dir>/<keystore name>.host.redb`)
//! - `MOONPROOF_WALLET_SYNC_INTERVAL_SECS` — delta-sync cadence (default 3)

#![recursion_limit = "512"]

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use moonproof_wallet::session::{
    connect_node, derive_wallet, network_id_for_chain_kind, preset_by_name, NetworkConfig,
    WalletSession,
};
use moonproof_wallet_server::{HostPersistence, ServerConfig, DEFAULT_PORT};

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,hyper=warn".into()),
        )
        .init();

    let keystore_path = PathBuf::from(
        std::env::var("MOONPROOF_KEYSTORE_PATH")
            .map_err(|_| anyhow!("MOONPROOF_KEYSTORE_PATH is required"))?,
    );
    let password = std::env::var("MOONPROOF_WALLET_PASSWORD")
        .map_err(|_| anyhow!("MOONPROOF_WALLET_PASSWORD is required"))?;

    let network = resolve_network()?;

    let file = moonproof_keystore::format::read(&keystore_path)
        .map_err(|e| anyhow!("read keystore {}: {e}", keystore_path.display()))?;
    let seed = moonproof_keystore::format::unlock_encrypted_seed(&file, password.as_bytes())
        .map_err(|e| anyhow!("unlock keystore: {e}"))?;

    let wallet = seed
        .expose(|s| derive_wallet(&s.0, &network))
        .map_err(|e| anyhow!("derive wallet from seed: {e}"))?;
    let node = connect_node(&network).await.context("connect to node")?;
    let session = WalletSession {
        network: network.clone(),
        wallet,
        node,
    };

    let addr: SocketAddr = std::env::var("MOONPROOF_WALLET_SERVER_ADDR")
        .unwrap_or_else(|_| format!("127.0.0.1:{DEFAULT_PORT}"))
        .parse()
        .context("parse MOONPROOF_WALLET_SERVER_ADDR")?;
    let sync_interval = std::env::var("MOONPROOF_WALLET_SYNC_INTERVAL_SECS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .map_or(
            moonproof_wallet_server::DEFAULT_SYNC_INTERVAL,
            Duration::from_secs,
        );
    let auth_token = std::env::var("MOONPROOF_WALLET_SERVER_TOKEN").ok();

    let db_path = std::env::var("MOONPROOF_WALLET_DB").map_or_else(
        |_| {
            let stem = keystore_path
                .file_stem()
                .map_or_else(|| "wallet".to_owned(), |s| s.to_string_lossy().into_owned());
            keystore_path
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .join(format!("{stem}.host.redb"))
        },
        PathBuf::from,
    );
    let account_id = moonproof_contracts::providers::wallet_disk::default_account_id_for(
        &session.wallet,
        &session.network,
    );
    let storage_password =
        moonproof_contracts::providers::wallet_disk::derive_password_for(&session.wallet)
            .map_err(|e| anyhow!("derive snapshot-store password: {e}"))?;

    let config = ServerConfig {
        addr,
        sync_interval,
        auth_token,
        persistence: Some(HostPersistence {
            db_path,
            account_id,
            password: storage_password,
        }),
    };

    moonproof_wallet_server::run_server(config, session).await
}

fn resolve_network() -> Result<NetworkConfig> {
    if let Ok(name) = std::env::var("MOONPROOF_NETWORK") {
        return preset_by_name(&name)
            .ok_or_else(|| anyhow!("unknown network preset `{name}`"))?
            .authenticated_from_env();
    }
    let node_ws = std::env::var("MOONPROOF_NODE_WS").ok();
    let indexer_http = std::env::var("MOONPROOF_INDEXER_HTTP").ok();
    match (node_ws, indexer_http) {
        (Some(node_ws), Some(indexer_http)) => {
            let chain_kind =
                std::env::var("MOONPROOF_CHAIN_KIND").unwrap_or_else(|_| "localdev".to_owned());
            let network_id = network_id_for_chain_kind(&chain_kind, &chain_kind);
            Ok(NetworkConfig {
                name: chain_kind.clone(),
                indexer_http,
                node_ws,
                proof_server_url: None,
                proof_server_remote_url: None,
                network_id,
                chain_kind,
            })
        }
        _ => bail!(
            "set MOONPROOF_NETWORK=<preset> or both MOONPROOF_NODE_WS and MOONPROOF_INDEXER_HTTP"
        ),
    }
}
