pub mod handlers;
pub mod interceptor;

use std::sync::Arc;

use axum::routing::{get, post};
use axum::Router;
use tokio::sync::mpsc;
use tower_http::cors::CorsLayer;

use crate::state::IncomingRequest;

use self::handlers::EmbeddedState;

/// Shared state for the embedded Axum server.
#[derive(Clone)]
pub struct ServerState {
    pub engine: Arc<moonproof_prover::ProverEngine>,
    pub request_tx: mpsc::Sender<IncomingRequest>,
}

/// Start the embedded Midnight-compatible proof server.
///
/// This runs a lightweight Axum server on `127.0.0.1:{port}`.
/// The `/prove` endpoint is intercepted to require user approval via the Dioxus UI.
/// All other endpoints (health, version, ready, etc.) work identically to the standalone server.
pub async fn start_embedded_server(
    port: u16,
    engine: Arc<moonproof_prover::ProverEngine>,
    request_tx: mpsc::Sender<IncomingRequest>,
) -> anyhow::Result<()> {
    let state = ServerState { engine, request_tx };
    let embedded = EmbeddedState::from(state.clone());

    let app = Router::new()
        // Midnight-compatible endpoints
        .route("/health", get(handlers::health))
        .route("/", get(handlers::health))
        .route("/version", get(handlers::version))
        .route("/ready", get(handlers::ready))
        .route("/proof-versions", get(handlers::proof_versions))
        .route("/k", post(handlers::extract_k))
        .route("/check", post(handlers::check_proof))
        .route("/fetch-params/{k}", get(handlers::fetch_params))
        // Intercepted prove endpoint — requires user approval
        .route("/prove", post(interceptor::prove_with_approval))
        // Whole-tx prove (deprecated upstream but kept for SDK compat).
        // Not gated through the UI — TODO: route through interceptor
        // once whole-tx approval semantics are designed.
        .route("/prove-tx", post(handlers::prove_tx))
        .layer(CorsLayer::permissive())
        .with_state(embedded);

    let listener = tokio::net::TcpListener::bind(format!("127.0.0.1:{port}")).await?;
    tracing::info!(port, "Embedded proof server listening");
    axum::serve(listener, app).await?;
    Ok(())
}
