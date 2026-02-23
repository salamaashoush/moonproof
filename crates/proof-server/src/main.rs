//! Midnight-compatible HTTP proof server.
//!
//! Implements the standard Midnight proof-server API on port 6300,
//! using midnight-prover-core for proof generation instead of the
//! Docker-based proof server.

use std::sync::Arc;

use axum::routing::{get, post};
use axum::Router;
use midnight_prover_core::{ProverEngine, SrsManager};
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;
use tracing::{error, info};
use tracing_subscriber::EnvFilter;

mod handlers;

#[derive(Clone)]
pub struct AppState {
    pub engine: Arc<ProverEngine>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("info".parse()?))
        .init();

    let port = std::env::var("PORT")
        .unwrap_or_else(|_| "6300".to_string())
        .parse::<u16>()?;

    let srs = Arc::new(SrsManager::from_env());

    // Preload common SRS sizes
    info!("Preloading SRS parameters...");
    if let Err(e) = srs.preload(&[10, 11, 12, 13, 14, 15]) {
        error!("Failed to preload SRS (will load on demand): {e}");
    }

    let engine = Arc::new(ProverEngine::new(srs));

    let state = AppState { engine };

    let app = Router::new()
        // Standard Midnight proof-server endpoints
        .route("/health", get(handlers::health))
        .route("/version", get(handlers::version))
        .route("/ready", get(handlers::ready))
        .route("/proof-versions", get(handlers::proof_versions))
        .route("/k", post(handlers::extract_k))
        .route("/check", post(handlers::check_proof))
        .route("/prove", post(handlers::prove))
        // Extended JSON API for easier integration
        .route("/api/prove", post(handlers::prove_json))
        .route("/api/verify", post(handlers::verify_json))
        .route("/api/circuit-info", post(handlers::circuit_info))
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{port}")).await?;
    info!("Proof server listening on port {port}");

    axum::serve(listener, app).await?;
    Ok(())
}
