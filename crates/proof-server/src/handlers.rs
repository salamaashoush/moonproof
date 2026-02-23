//! HTTP request handlers for the proof server.

use std::collections::HashMap;
use axum::{
    body::Bytes,
    extract::State,
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use midnight_prover_core::{IrValue, ProverEngine};
use serde::{Deserialize, Serialize};
use tracing::error;

use crate::AppState;

// === Standard Midnight proof-server endpoints ===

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
        "engine": "midnight-zk",
    }))
}

/// GET /ready - Readiness check
pub async fn ready(State(state): State<AppState>) -> impl IntoResponse {
    // Check if at least k=10 SRS is available
    let ready = state.engine.srs().is_cached(10);
    if ready {
        (StatusCode::OK, Json(serde_json::json!({ "ready": true })))
    } else {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({ "ready": false, "reason": "SRS not loaded" })),
        )
    }
}

/// GET /proof-versions - Available proof types
pub async fn proof_versions() -> impl IntoResponse {
    Json(serde_json::json!({
        "versions": ["v1"],
        "transcript_hash": "blake2b",
        "curve": "BLS12-381",
    }))
}

/// POST /k - Extract k from a ZKIR circuit
///
/// The standard Midnight protocol sends raw binary (tagged serialization).
/// We also support JSON for easier integration.
pub async fn extract_k(
    State(_state): State<AppState>,
    body: Bytes,
) -> impl IntoResponse {
    // Try JSON first
    if let Ok(req) = serde_json::from_slice::<KRequest>(&body) {
        return match ProverEngine::parse_zkir(&req.zkir) {
            Ok(relation) => {
                let k = ProverEngine::circuit_k(&relation);
                (StatusCode::OK, Json(serde_json::json!({ "k": k }))).into_response()
            }
            Err(e) => (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": e.to_string() })),
            )
                .into_response(),
        };
    }

    // For now, return an error for binary format
    (
        StatusCode::BAD_REQUEST,
        Json(serde_json::json!({
            "error": "Expected JSON body with 'zkir' field. Binary tagged format not yet supported."
        })),
    )
        .into_response()
}

/// POST /check - Verify a proof
pub async fn check_proof(
    State(state): State<AppState>,
    body: Bytes,
) -> impl IntoResponse {
    // Try JSON
    if let Ok(req) = serde_json::from_slice::<VerifyRequest>(&body) {
        return match do_verify(&state, &req).await {
            Ok(valid) => (
                StatusCode::OK,
                Json(serde_json::json!({ "valid": valid })),
            )
                .into_response(),
            Err(e) => (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": e })),
            )
                .into_response(),
        };
    }

    (
        StatusCode::BAD_REQUEST,
        Json(serde_json::json!({
            "error": "Expected JSON body. Binary tagged format not yet supported."
        })),
    )
        .into_response()
}

/// POST /prove - Generate a proof
///
/// Standard Midnight endpoint. Accepts JSON with zkir and witness.
pub async fn prove(
    State(state): State<AppState>,
    body: Bytes,
) -> impl IntoResponse {
    // Try JSON
    if let Ok(req) = serde_json::from_slice::<ProveRequest>(&body) {
        return match do_prove(&state, &req).await {
            Ok(result) => (StatusCode::OK, Json(result)).into_response(),
            Err(e) => {
                error!("Prove failed: {e}");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "error": e })),
                )
                    .into_response()
            }
        };
    }

    (
        StatusCode::BAD_REQUEST,
        Json(serde_json::json!({
            "error": "Expected JSON body. Binary tagged format not yet supported."
        })),
    )
        .into_response()
}

// === Extended JSON API ===

/// POST /api/prove - JSON proof generation
pub async fn prove_json(
    State(state): State<AppState>,
    Json(req): Json<ProveRequest>,
) -> impl IntoResponse {
    match do_prove(&state, &req).await {
        Ok(result) => (StatusCode::OK, Json(result)).into_response(),
        Err(e) => {
            error!("Prove failed: {e}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": e })),
            )
                .into_response()
        }
    }
}

/// POST /api/verify - JSON proof verification
pub async fn verify_json(
    State(state): State<AppState>,
    Json(req): Json<VerifyRequest>,
) -> impl IntoResponse {
    match do_verify(&state, &req).await {
        Ok(valid) => (
            StatusCode::OK,
            Json(serde_json::json!({ "valid": valid })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response(),
    }
}

/// POST /api/circuit-info - Get circuit information
pub async fn circuit_info(
    State(_state): State<AppState>,
    Json(req): Json<KRequest>,
) -> impl IntoResponse {
    match ProverEngine::parse_zkir(&req.zkir) {
        Ok(relation) => {
            let k = ProverEngine::circuit_k(&relation);
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "k": k,
                    "rows": 1 << k,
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
pub struct ProveRequest {
    /// ZKIR circuit as JSON string
    pub zkir: String,
    /// Witness as JSON object mapping names to hex-encoded byte values
    pub witness: HashMap<String, String>,
}

#[derive(Deserialize)]
pub struct VerifyRequest {
    /// ZKIR circuit as JSON string
    pub zkir: String,
    /// Witness for computing public inputs
    pub witness: HashMap<String, String>,
    /// Proof as hex-encoded string
    pub proof: String,
}

#[derive(Deserialize)]
pub struct KRequest {
    /// ZKIR circuit as JSON string
    pub zkir: String,
}

#[derive(Serialize)]
pub struct ProveResponse {
    pub proof: String,
    pub duration_ms: u64,
    pub k: u32,
    pub proof_size: usize,
}

// === Internal helpers ===

async fn do_prove(state: &AppState, req: &ProveRequest) -> Result<ProveResponse, String> {
    let zkir = req.zkir.clone();
    let witness_raw = req.witness.clone();
    let engine = state.engine.clone();

    tokio::task::spawn_blocking(move || {
        let relation =
            ProverEngine::parse_zkir(&zkir).map_err(|e| format!("ZKIR parse: {e}"))?;

        let witness = parse_witness_map(&witness_raw)?;

        let result = engine
            .prove(&relation, witness)
            .map_err(|e| format!("Prove: {e}"))?;

        Ok(ProveResponse {
            proof: hex::encode(&result.proof),
            duration_ms: result.duration_ms,
            k: result.k,
            proof_size: result.proof.len(),
        })
    })
    .await
    .map_err(|e| format!("Task join: {e}"))?
}

async fn do_verify(state: &AppState, req: &VerifyRequest) -> Result<bool, String> {
    let zkir = req.zkir.clone();
    let witness_raw = req.witness.clone();
    let proof_hex = req.proof.clone();
    let engine = state.engine.clone();

    tokio::task::spawn_blocking(move || {
        let relation =
            ProverEngine::parse_zkir(&zkir).map_err(|e| format!("ZKIR parse: {e}"))?;

        let witness = parse_witness_map(&witness_raw)?;
        let proof = hex::decode(&proof_hex).map_err(|e| format!("Hex decode: {e}"))?;

        let vk = engine
            .setup_vk(&relation)
            .map_err(|e| format!("VK setup: {e}"))?;
        let instance = ProverEngine::public_inputs(&relation, witness)
            .map_err(|e| format!("Public inputs: {e}"))?;

        match engine.verify(&vk, &instance, &proof) {
            Ok(()) => Ok(true),
            Err(_) => Ok(false),
        }
    })
    .await
    .map_err(|e| format!("Task join: {e}"))?
}

fn parse_witness_map(
    raw: &HashMap<String, String>,
) -> Result<HashMap<&'static str, IrValue>, String> {
    let mut witness = HashMap::new();
    for (k, v) in raw {
        let key: &'static str = Box::leak(k.clone().into_boxed_str());
        let bytes = hex::decode(v).map_err(|e| format!("Hex decode for '{k}': {e}"))?;
        witness.insert(key, IrValue::Bytes(bytes));
    }
    Ok(witness)
}

fn chrono_timestamp() -> String {
    // Simple timestamp without pulling in chrono
    let duration = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}", duration.as_secs())
}
