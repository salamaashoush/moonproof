//! Midnight-compatible HTTP handlers for the embedded proof server.
//!
//! These are adapted from `crates/proof-server/src/handlers.rs` to work with
//! the app's `ServerState` instead of the standalone server's `AppState`.

use std::sync::Arc;

use axum::{body::Bytes, extract::State, http::StatusCode, response::IntoResponse, Json};
use moonproof_prover::{
    parse_zkir_tagged, tagged_deserialize, tagged_serialize, ProofPreimageVersioned, ProverEngine,
    WrappedIr,
};
use tokio::sync::mpsc;
use tracing::{error, info};

use crate::state::IncomingRequest;

/// Axum state for the embedded server.
#[derive(Clone)]
pub struct EmbeddedState {
    pub engine: Arc<ProverEngine>,
    pub request_tx: mpsc::Sender<IncomingRequest>,
}

impl From<super::ServerState> for EmbeddedState {
    fn from(s: super::ServerState) -> Self {
        Self {
            engine: s.engine,
            request_tx: s.request_tx,
        }
    }
}

/// GET /health
pub async fn health() -> impl IntoResponse {
    Json(serde_json::json!({
        "status": "ok",
        "timestamp": iso8601_now(),
    }))
}

/// GET /version
pub async fn version() -> impl IntoResponse {
    env!("CARGO_PKG_VERSION").to_string()
}

/// GET /ready
pub async fn ready() -> impl IntoResponse {
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "status": "ok",
            "jobsProcessing": 0,
            "jobsPending": 0,
            "jobCapacity": 0,
            "timestamp": iso8601_now(),
        })),
    )
}

/// GET /proof-versions
pub async fn proof_versions() -> impl IntoResponse {
    "[\"V2\"]"
}

/// POST /k — Extract circuit size from binary ZKIR (v2 or v3).
pub async fn extract_k(body: Bytes) -> impl IntoResponse {
    match parse_zkir_tagged(&body[..]) {
        Ok(ir) => (StatusCode::OK, format!("{}", ir.k())).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, format!("{e}")).into_response(),
    }
}

/// POST /check — Verify proof preimage constraints.
pub async fn check_proof(body: Bytes) -> impl IntoResponse {
    let result = tagged_deserialize::<(ProofPreimageVersioned, Option<WrappedIr>)>(&body[..]);

    let (ppi_versioned, wrapped_ir) = match result {
        Ok(v) => v,
        Err(e) => {
            return (StatusCode::BAD_REQUEST, format!("{e}")).into_response();
        }
    };

    let preimage = ppi_versioned.inner();

    let ir_data = match wrapped_ir {
        Some(WrappedIr(data)) => data,
        None => {
            return (
                StatusCode::BAD_REQUEST,
                "IR source required (no built-in key resolver available)".to_string(),
            )
                .into_response();
        }
    };

    let ir = match parse_zkir_tagged(&ir_data[..]) {
        Ok(ir) => ir,
        Err(e) => {
            return (StatusCode::BAD_REQUEST, format!("Failed to parse IR: {e}")).into_response();
        }
    };

    match ir.check(preimage) {
        Ok(pi_skips) => {
            let result: Vec<Option<u64>> =
                pi_skips.into_iter().map(|i| i.map(|v| v as u64)).collect();
            let mut response = Vec::new();
            match tagged_serialize(&result, &mut response) {
                Ok(()) => (StatusCode::OK, response).into_response(),
                Err(e) => {
                    error!("Failed to serialize check result: {e}");
                    (StatusCode::INTERNAL_SERVER_ERROR, format!("{e}")).into_response()
                }
            }
        }
        Err(e) => (StatusCode::BAD_REQUEST, format!("{e}")).into_response(),
    }
}

/// POST /prove-tx — Prove a whole `Transaction` in one call.
///
/// Thin HTTP wrapper around [`ProverEngine::prove_tx_bytes`] — payload
/// shape, dispatch, semaphore-bounded rayon-pool concurrency, and
/// serialization all live in the prover crate so the standalone
/// proof-server reuses the same code path. Upstream marks this
/// deprecated; kept for SDK compatibility.
///
/// TODO: route through the UI interceptor once whole-tx approval
/// semantics are designed.
pub async fn prove_tx(State(state): State<EmbeddedState>, body: Bytes) -> impl IntoResponse {
    match state.engine.prove_tx_bytes(&body).await {
        Ok(response) => {
            info!(proof_size = response.len(), "Tx proved");
            (StatusCode::OK, response).into_response()
        }
        Err(e) => {
            error!("prove-tx failed: {e}");
            (StatusCode::BAD_REQUEST, format!("{e}")).into_response()
        }
    }
}

/// GET /fetch-params/:k — Pre-fetch SRS parameters.
pub async fn fetch_params(
    State(state): State<EmbeddedState>,
    axum::extract::Path(k): axum::extract::Path<u8>,
) -> impl IntoResponse {
    if k > 25 {
        return (
            StatusCode::BAD_REQUEST,
            format!("k must be 0..=25, got {k}"),
        )
            .into_response();
    }
    tracing::info!(k, "Fetching SRS parameters");
    match state.engine.fetch_srs(k).await {
        Ok(()) => (StatusCode::OK, "success").into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, format!("{e}")).into_response(),
    }
}

fn iso8601_now() -> String {
    chrono::Utc::now().to_rfc3339()
}
