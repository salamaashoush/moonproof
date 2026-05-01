//! Moonproof HTTP proof server.
//!
//! Implements the Midnight proof-server binary protocol for compatibility
//! with the Midnight JS SDK's `httpClientProofProvider`.
//!
//! SRS parameters are downloaded on demand from the Midnight S3 bucket
//! and cached locally.

use std::sync::Arc;

use axum::extract::DefaultBodyLimit;
use axum::routing::{get, post};
use axum::Router;
use moonproof_prover::{MidnightDataProvider, ProverEngine};
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;
use tracing::info;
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

    // MidnightDataProvider handles SRS download/cache automatically
    let params = Arc::new(
        MidnightDataProvider::new(
            midnight_base_crypto::data_provider::FetchMode::OnDemand,
            midnight_base_crypto::data_provider::OutputMode::Log,
            Vec::new(),
        )
        .expect("Failed to initialize data provider"),
    );

    let engine = Arc::new(ProverEngine::new(params));

    let state = AppState { engine };

    let app = Router::new()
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
        .layer(DefaultBodyLimit::max(256 * 1024 * 1024)) // 256MB for large proving keys
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{port}")).await?;
    info!("Moonproof server listening on port {port}");
    info!("SRS parameters will be downloaded on demand");

    axum::serve(listener, app).await?;
    Ok(())
}
