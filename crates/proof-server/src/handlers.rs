//! HTTP request handlers for the Moonproof server.
//!
//! Implements the Midnight binary protocol for SDK compatibility.
//! Response formats match the official midnight-ledger proof-server exactly.

use axum::{
    body::Bytes,
    extract::State,
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use moonproof_prover::{
    tagged_deserialize, tagged_serialize, Fr, Proof, ProofPreimageVersioned, ProofVersioned,
    ProverEngine, ProvingKeyMaterial, WrappedIr,
};
use midnight_zkir::IrSource;
use serde::Deserialize;
use tracing::{error, info};

use crate::AppState;

// === Midnight-compatible proof-server endpoints ===

/// GET /health — Health check.
///
/// Returns: `{"status": "ok", "timestamp": "<ISO8601>"}`
pub async fn health() -> impl IntoResponse {
    Json(serde_json::json!({
        "status": "ok",
        "timestamp": iso8601_now(),
    }))
}

/// GET / — Root health check (alias).
pub async fn root_health() -> impl IntoResponse {
    health().await
}

/// GET /version — Server version.
///
/// Returns: plain text version string (matches official format).
pub async fn version() -> impl IntoResponse {
    env!("CARGO_PKG_VERSION").to_string()
}

/// GET /ready — Readiness check.
///
/// Returns: `{"status": "ok"|"busy", "jobsProcessing": N, "jobsPending": N, "jobCapacity": N, "timestamp": "<ISO8601>"}`
/// Status 200 when ok, 503 when busy.
pub async fn ready() -> impl IntoResponse {
    // We don't have a worker pool with capacity tracking yet,
    // so we always report ok with zero jobs.
    let status = "ok";
    let code = StatusCode::OK;

    (
        code,
        Json(serde_json::json!({
            "status": status,
            "jobsProcessing": 0,
            "jobsPending": 0,
            "jobCapacity": 0,
            "timestamp": iso8601_now(),
        })),
    )
}

/// GET /proof-versions — Supported proof types.
///
/// Returns: debug format list of supported proof versions.
pub async fn proof_versions() -> impl IntoResponse {
    // Match official format: debug representation of enum variants
    "[\"V2\"]"
}

/// POST /k — Extract circuit size k from a ZKIR.
///
/// Request: binary tagged `IrSource`
/// Response: plain text decimal k value
pub async fn extract_k(body: Bytes) -> impl IntoResponse {
    match tagged_deserialize::<IrSource>(&body[..]) {
        Ok(ir) => {
            let k = ProverEngine::circuit_k(&ir);
            (StatusCode::OK, format!("{k}")).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, format!("{e}")).into_response(),
    }
}

/// POST /check — Verify a proof preimage (check constraints without proving).
///
/// Request: binary tagged `(ProofPreimageVersioned, Option<WrappedIr>)`
/// Response: binary tagged `Vec<Option<u64>>`
pub async fn check_proof(body: Bytes) -> impl IntoResponse {
    let result =
        tagged_deserialize::<(ProofPreimageVersioned, Option<WrappedIr>)>(&body[..]);

    let (ppi_versioned, wrapped_ir) = match result {
        Ok(v) => v,
        Err(e) => {
            return (StatusCode::BAD_REQUEST, format!("{e}")).into_response();
        }
    };

    let preimage = ppi_versioned.inner();

    // Resolve IR: use provided IR or return error
    // (official server resolves from built-in keys; we require it to be provided)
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

    let ir = match tagged_deserialize::<IrSource>(&ir_data[..]) {
        Ok(ir) => ir,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                format!("Failed to parse IR: {e}"),
            )
                .into_response();
        }
    };

    match preimage.check(&ir) {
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

/// POST /prove — Generate a proof.
///
/// Request: binary tagged `(ProofPreimageVersioned, Option<ProvingKeyMaterial>, Option<Fr>)`
/// Response: binary tagged `ProofVersioned`
pub async fn prove(State(state): State<AppState>, body: Bytes) -> impl IntoResponse {
    let result = tagged_deserialize::<(
        ProofPreimageVersioned,
        Option<ProvingKeyMaterial>,
        Option<Fr>,
    )>(&body[..]);

    let (ppi_versioned, proving_key_material, binding_input) = match result {
        Ok(v) => v,
        Err(e) => {
            return (StatusCode::BAD_REQUEST, format!("{e}")).into_response();
        }
    };

    let preimage = ppi_versioned.inner().clone();

    let engine = state.engine.clone();
    let handle = tokio::runtime::Handle::current();
    match tokio::task::spawn_blocking(move || {
        handle.block_on(engine.prove_preimage(&preimage, proving_key_material, binding_input))
    })
    .await
    {
        Ok(Ok(result)) => {
            // Wrap in ProofVersioned::V2 to match official response format
            let proof_versioned = ProofVersioned::V2(Proof(result.proof));
            let mut response = Vec::new();
            match tagged_serialize(&proof_versioned, &mut response) {
                Ok(()) => {
                    info!(
                        duration_ms = result.duration_ms,
                        proof_size = response.len(),
                        "Proof generated"
                    );
                    (StatusCode::OK, response).into_response()
                }
                Err(e) => {
                    error!("Failed to serialize proof: {e}");
                    (StatusCode::INTERNAL_SERVER_ERROR, format!("{e}")).into_response()
                }
            }
        }
        Ok(Err(e)) => {
            error!("Prove failed: {e}");
            (StatusCode::BAD_REQUEST, format!("{e}")).into_response()
        }
        Err(e) => {
            error!("Task join error: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, format!("{e}")).into_response()
        }
    }
}

/// GET /fetch-params/{k} — Pre-fetch SRS parameters for a given circuit size.
///
/// Returns: plain text "success"
pub async fn fetch_params(
    State(state): State<AppState>,
    axum::extract::Path(k): axum::extract::Path<u8>,
) -> impl IntoResponse {
    if k > 25 {
        return (
            StatusCode::BAD_REQUEST,
            format!("k must be 0..=25, got {k}"),
        )
            .into_response();
    }
    info!(k, "Fetching SRS parameters");
    match state.engine.fetch_srs(k).await {
        Ok(()) => (StatusCode::OK, "success").into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, format!("{e}")).into_response(),
    }
}

// === Extended JSON API for testing/debugging ===

/// POST /api/circuit-info — Get circuit information from ZKIR JSON.
pub async fn circuit_info(Json(req): Json<KRequest>) -> impl IntoResponse {
    match ProverEngine::parse_zkir(&req.zkir) {
        Ok(ir) => {
            let model = ir.model();
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "k": model.k(),
                    "rows": model.rows(),
                })),
            )
                .into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

// === Request/Response types ===

#[derive(Deserialize)]
pub struct KRequest {
    /// ZKIR circuit as JSON string
    pub zkir: String,
}

// === Internal helpers ===

fn iso8601_now() -> String {
    chrono::Utc::now().to_rfc3339()
}
