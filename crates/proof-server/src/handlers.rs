//! HTTP request handlers for the proof server.
//!
//! Implements both the standard Midnight binary protocol (for SDK compatibility)
//! and a JSON convenience API for testing/debugging.

use axum::{
    body::Bytes,
    extract::State,
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use midnight_prover_core::{
    tagged_deserialize, tagged_serialize, Fr, ProofPreimage, ProverEngine,
    ProvingKeyMaterial,
};
use midnight_transient_crypto::proofs::Proof;
use midnight_zkir::IrSource;
use serde::Deserialize;
use tracing::{error, info};

use crate::AppState;

// === Standard Midnight proof-server endpoints (binary protocol) ===

/// GET /health - Health check
pub async fn health() -> impl IntoResponse {
    Json(serde_json::json!({
        "status": "ok",
        "timestamp": chrono_timestamp(),
    }))
}

/// GET /version - Server version
pub async fn version() -> impl IntoResponse {
    Json(serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "backend": "midnight-prover-core",
        "engine": "midnight-ledger-zkir-v2",
    }))
}

/// GET /ready - Readiness check
pub async fn ready() -> impl IntoResponse {
    (StatusCode::OK, Json(serde_json::json!({ "ready": true })))
}

/// GET /proof-versions - Available proof types
pub async fn proof_versions() -> impl IntoResponse {
    Json(serde_json::json!({
        "versions": ["v1"],
        "transcript_hash": "blake2b",
        "curve": "BLS12-381",
    }))
}

/// POST /k - Extract k from a ZKIR circuit.
///
/// Accepts either:
/// - Binary tagged `IrSource` (standard Midnight protocol)
/// - JSON `{ "zkir": "..." }` (convenience API)
pub async fn extract_k(body: Bytes) -> impl IntoResponse {
    // Try binary tagged format first (standard Midnight protocol)
    if let Ok(ir) = tagged_deserialize::<IrSource>(&body[..]) {
        let k = ProverEngine::circuit_k(&ir);
        return (StatusCode::OK, format!("{k}")).into_response();
    }

    // Try JSON format (convenience)
    if let Ok(req) = serde_json::from_slice::<KRequest>(&body) {
        return match ProverEngine::parse_zkir(&req.zkir) {
            Ok(ir) => {
                let k = ProverEngine::circuit_k(&ir);
                (StatusCode::OK, Json(serde_json::json!({ "k": k }))).into_response()
            }
            Err(e) => (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": e.to_string() })),
            )
                .into_response(),
        };
    }

    (
        StatusCode::BAD_REQUEST,
        Json(serde_json::json!({
            "error": "Expected binary tagged IrSource or JSON body with 'zkir' field."
        })),
    )
        .into_response()
}

/// POST /check - Verify a proof preimage (check constraints without proving).
///
/// Accepts binary tagged `(ProofPreimage, Option<WrappedIr>)`.
pub async fn check_proof(body: Bytes) -> impl IntoResponse {
    // Try binary tagged format: (ProofPreimage, Option<Vec<u8>>)
    match tagged_deserialize::<(ProofPreimage, Option<Vec<u8>>)>(&body[..]) {
        Ok((preimage, ir_bytes)) => {
            let ir_data = match ir_bytes {
                Some(data) => data,
                None => {
                    return (
                        StatusCode::BAD_REQUEST,
                        Json(serde_json::json!({ "error": "IR source required" })),
                    )
                        .into_response();
                }
            };

            match tagged_deserialize::<IrSource>(&ir_data[..]) {
                Ok(ir) => match preimage.check(&ir) {
                    Ok(pi_skips) => {
                        let result: Vec<Option<u64>> =
                            pi_skips.into_iter().map(|i| i.map(|i| i as u64)).collect();
                        let mut response = Vec::new();
                        match tagged_serialize(&result, &mut response) {
                            Ok(()) => (StatusCode::OK, response).into_response(),
                            Err(e) => (
                                StatusCode::INTERNAL_SERVER_ERROR,
                                Json(serde_json::json!({ "error": e.to_string() })),
                            )
                                .into_response(),
                        }
                    }
                    Err(e) => (
                        StatusCode::BAD_REQUEST,
                        Json(serde_json::json!({ "error": e.to_string() })),
                    )
                        .into_response(),
                },
                Err(e) => (
                    StatusCode::BAD_REQUEST,
                    Json(serde_json::json!({ "error": format!("Failed to parse IR: {e}") })),
                )
                    .into_response(),
            }
        }
        Err(_) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": "Expected binary tagged (ProofPreimage, Option<WrappedIr>)"
            })),
        )
            .into_response(),
    }
}

/// POST /prove - Generate a proof.
///
/// Accepts either:
/// - Binary tagged `(ProofPreimage, Option<ProvingKeyMaterial>, Option<Fr>)` (standard)
/// - JSON `{ "zkir": "...", "witness": {...} }` (convenience — NOT supported yet,
///   requires full ProofPreimage construction by the SDK)
pub async fn prove(State(state): State<AppState>, body: Bytes) -> impl IntoResponse {
    // Try binary tagged format (standard Midnight protocol)
    if let Ok((preimage, data, binding_input)) =
        tagged_deserialize::<(ProofPreimage, Option<ProvingKeyMaterial>, Option<Fr>)>(&body[..])
    {
        let proving_key_material = match data {
            Some(pkm) => pkm,
            None => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(serde_json::json!({
                        "error": "ProvingKeyMaterial required (standalone server has no built-in key resolver)"
                    })),
                )
                    .into_response();
            }
        };

        let engine = state.engine.clone();
        match tokio::task::spawn_blocking(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(engine.prove_preimage(&preimage, proving_key_material, binding_input))
        })
        .await
        {
            Ok(Ok(result)) => {
                let proof = Proof(result.proof);
                let mut response = Vec::new();
                match tagged_serialize(&proof, &mut response) {
                    Ok(()) => (StatusCode::OK, response).into_response(),
                    Err(e) => {
                        error!("Failed to serialize proof: {e}");
                        (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            Json(serde_json::json!({ "error": e.to_string() })),
                        )
                            .into_response()
                    }
                }
            }
            Ok(Err(e)) => {
                error!("Prove failed: {e}");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "error": e.to_string() })),
                )
                    .into_response()
            }
            Err(e) => {
                error!("Task join error: {e}");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "error": e.to_string() })),
                )
                    .into_response()
            }
        }
    } else {
        (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": "Expected binary tagged (ProofPreimage, Option<ProvingKeyMaterial>, Option<Fr>). \
                          Use the Midnight JS SDK's httpClientProofProvider to send requests."
            })),
        )
            .into_response()
    }
}

// === Extended JSON API for testing/debugging ===

/// POST /api/circuit-info - Get circuit information from ZKIR JSON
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

/// GET /fetch-params/:k - Pre-fetch SRS parameters for a given k value
pub async fn fetch_params(
    State(state): State<AppState>,
    axum::extract::Path(k): axum::extract::Path<u8>,
) -> impl IntoResponse {
    if k > 25 {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "k must be <= 25" })),
        )
            .into_response();
    }
    info!(k, "Fetching SRS parameters");
    match state.engine.fetch_srs(k).await {
        Ok(()) => (StatusCode::OK, "success").into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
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

fn chrono_timestamp() -> String {
    let duration = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}", duration.as_secs())
}
