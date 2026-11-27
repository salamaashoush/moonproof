//! Moonproof HTTP proof server, library form.
//!
//! Implements the Midnight proof-server binary protocol for compatibility
//! with the Midnight JS SDK's `httpClientProofProvider`. Both the
//! standalone `moonproof-server` binary and the `moonproof prove serve`
//! CLI subcommand drive the same [`run_server`] entry point so the two
//! never drift.

use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::{Context, Result};
use axum::extract::DefaultBodyLimit;
use axum::routing::{get, post};
use axum::Router;
use moonproof_prover::{MidnightDataProvider, ProverEngine};
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;
use tracing::info;

pub mod handlers;

/// Default body cap. The biggest payload is a `ProvingKeyMaterial`
/// blob; published Midnight circuits stay well under 256 MiB.
pub const DEFAULT_BODY_LIMIT_BYTES: usize = 256 * 1024 * 1024;

/// Default port. Matches the upstream `midnight-proof-server`.
pub const DEFAULT_PORT: u16 = 6300;

#[derive(Clone)]
pub struct AppState {
    pub engine: Arc<ProverEngine>,
}

/// Connection / capacity knobs for [`run_server`]. Use [`Default`]
/// for the upstream-compatible defaults; override fields on top.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// Bind address. `0.0.0.0:6300` by default — matches the official
    /// proof-server image so JS SDK callers don't need port mapping.
    pub addr: SocketAddr,
    /// Concurrent proof slots. `None` (default) lets `ProverEngine`
    /// pick `num_cpus()`. Override to throttle dev machines that
    /// can't dedicate every core to proving.
    pub max_concurrent: Option<usize>,
    /// Maximum request body size (axum [`DefaultBodyLimit`]). Defaults
    /// to [`DEFAULT_BODY_LIMIT_BYTES`].
    pub body_limit_bytes: usize,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            addr: SocketAddr::from(([0, 0, 0, 0], DEFAULT_PORT)),
            max_concurrent: None,
            body_limit_bytes: DEFAULT_BODY_LIMIT_BYTES,
        }
    }
}

/// Build a [`ProverEngine`] backed by the upstream `MidnightDataProvider`
/// (S3-fetched SRS, on-demand cache). Both the binary and the CLI
/// `prove` subcommands share this so SRS lookups land in the same
/// `~/.midnight` cache.
pub fn build_engine(max_concurrent: Option<usize>) -> Result<Arc<ProverEngine>> {
    let params = Arc::new(
        MidnightDataProvider::new(
            moonproof_ledger::base_crypto::data_provider::FetchMode::OnDemand,
            moonproof_ledger::base_crypto::data_provider::OutputMode::Log,
            Vec::new(),
        )
        .context("initialize MidnightDataProvider for the prover engine")?,
    );
    let engine = match max_concurrent {
        Some(n) => ProverEngine::with_concurrency(params, n),
        None => ProverEngine::new(params),
    };
    Ok(Arc::new(engine))
}

/// Construct the axum router exposing the Midnight binary protocol.
/// Visible so test harnesses can mount it onto an `oneshot` /
/// `TestServer` without binding a real port.
pub fn router(state: AppState, body_limit_bytes: usize) -> Router {
    Router::new()
        // Midnight-compatible proof-server endpoints (binary protocol)
        .route("/", get(handlers::root_health))
        .route("/health", get(handlers::health))
        .route("/version", get(handlers::version))
        .route("/ready", get(handlers::ready))
        .route("/proof-versions", get(handlers::proof_versions))
        .route("/k", post(handlers::extract_k))
        .route("/check", post(handlers::check_proof))
        .route("/prove", post(handlers::prove))
        .route("/prove-tx", post(handlers::prove_tx))
        // SRS management
        .route("/fetch-params/{k}", get(handlers::fetch_params))
        // Extended JSON API for testing/debugging
        .route("/api/circuit-info", post(handlers::circuit_info))
        .layer(DefaultBodyLimit::max(body_limit_bytes))
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// Bind to `config.addr` and run the proof server until the listener
/// errors out. Used by both the standalone binary and `moonproof prove
/// serve`.
pub async fn run_server(config: ServerConfig) -> Result<()> {
    let engine = build_engine(config.max_concurrent)?;
    let state = AppState { engine };
    let app = router(state, config.body_limit_bytes);
    let listener = tokio::net::TcpListener::bind(config.addr)
        .await
        .with_context(|| format!("bind {}", config.addr))?;
    info!("Moonproof server listening on {}", config.addr);
    info!("SRS parameters will be downloaded on demand");
    axum::serve(listener, app)
        .await
        .context("axum::serve loop")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    #[tokio::test]
    async fn ready_reports_real_engine_capacity() {
        let engine = build_engine(Some(3)).expect("build engine");
        let app = router(AppState { engine }, 1024 * 1024);
        let resp = app
            .oneshot(Request::get("/ready").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["status"], "ok");
        assert_eq!(json["jobsProcessing"], 0);
        assert_eq!(json["jobsPending"], 0);
        assert_eq!(json["jobCapacity"], 3);
    }
}
