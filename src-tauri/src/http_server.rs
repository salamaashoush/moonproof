use anyhow::Result;
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Json, Response},
    routing::{get, post},
    Router,
};
use serde::Serialize;
use std::sync::Arc;
use tokio::sync::RwLock;
use tower_http::cors::CorsLayer;
use tracing::info;

use crate::proof_engine::{ProofEngine, ProofRequest};
use crate::transaction_review::{TransactionReviewData, TransactionReviewer};

use midnight_serialize::{tagged_deserialize, tagged_serialize};
use midnight_ledger::structure::{ProofPreimageVersioned, ProofVersioned};
use midnight_transient_crypto::curve::Fr;
use midnight_transient_crypto::proofs::{ProvingKeyMaterial, WrappedIr};

#[derive(Clone)]
pub struct AppState {
    pub proof_engine: Arc<ProofEngine>,
    pub transaction_reviewer: Arc<RwLock<TransactionReviewer>>,
}

#[derive(Debug, Serialize)]
struct ApiError {
    error: String,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (StatusCode::INTERNAL_SERVER_ERROR, Json(self)).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(err: anyhow::Error) -> Self {
        ApiError {
            error: err.to_string(),
        }
    }
}

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
    timestamp: time::OffsetDateTime,
}

#[derive(Serialize)]
struct VersionResponse {
    version: &'static str,
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        timestamp: time::OffsetDateTime::now_utc(),
    })
}

async fn version() -> Json<VersionResponse> {
    Json(VersionResponse {
        version: env!("CARGO_PKG_VERSION"),
    })
}

async fn proof_versions() -> String {
    use introspection::Introspection;
    let mut fields = ProofVersioned::introspection().fields;
    fields.retain(|x| x != "Dummy");
    format!("{:?}", fields)
}

async fn fetch_k(Path(k): Path<u8>, State(state): State<AppState>) -> Result<String, (StatusCode, Json<ApiError>)> {
    if !(10..=24).contains(&k) {
        return Err((StatusCode::BAD_REQUEST, Json(ApiError {
            error: format!("k={k} out of range"),
        })));
    }

    state.proof_engine.ensure_k_params(k).await
        .map(|_| "success".to_string())
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiError {
            error: e.to_string(),
        })))
}

async fn check(
    State(state): State<AppState>,
    body: Bytes,
) -> Result<Vec<u8>, (StatusCode, Json<ApiError>)> {
    if body.is_empty() {
        return Err((StatusCode::BAD_REQUEST, Json(ApiError {
            error: "Empty request body".to_string(),
        })));
    }

    let (ppi, ir): (ProofPreimageVersioned, Option<WrappedIr>) =
        tagged_deserialize(&body[..]).map_err(|e| (StatusCode::BAD_REQUEST, Json(ApiError {
            error: format!("Failed to deserialize request: {}", e),
        })))?;

    let result = state.proof_engine.check_proof_with_ir(&ppi, ir).await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiError {
            error: e.to_string(),
        })))?;

    let mut response = Vec::new();
    tagged_serialize(&result, &mut response).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiError {
        error: format!("Failed to serialize response: {}", e),
    })))?;

    Ok(response)
}

async fn prove(
    State(state): State<AppState>,
    body: Bytes,
) -> Result<Vec<u8>, ApiError> {
    info!("Received /prove request");

    let (ppi, data, binding_input): (
        ProofPreimageVersioned,
        Option<ProvingKeyMaterial>,
        Option<Fr>,
    ) = tagged_deserialize(&body[..]).map_err(|e| ApiError {
        error: format!("Failed to deserialize request: {}", e),
    })?;

    // Show transaction review window
    let review_data = TransactionReviewData {
        proof_type: format!("{:?}", ppi),
        data: body.to_vec(),
        endpoint: "/prove".to_string(),
    };

    state.transaction_reviewer.write().await.review_transaction(review_data).await?;

    // Generate proof after user approval
    let proof = state.proof_engine.prove_raw_with_data(&ppi, data, binding_input).await?;

    let mut response = Vec::new();
    tagged_serialize(&proof, &mut response).map_err(|e| ApiError {
        error: format!("Failed to serialize response: {}", e),
    })?;

    Ok(response)
}

async fn prove_tx(
    State(state): State<AppState>,
    body: Bytes,
) -> Result<Vec<u8>, ApiError> {
    info!("Received /prove-tx request");

    // Show transaction review window
    let review_data = TransactionReviewData {
        proof_type: "Transaction".to_string(),
        data: body.to_vec(),
        endpoint: "/prove-tx".to_string(),
    };

    state.transaction_reviewer.write().await.review_transaction(review_data).await?;

    // Generate proof after user approval
    let request = ProofRequest {
        transaction: body.to_vec(),
        network_id: "mainnet".to_string(), // This should come from config
        platform_hints: Default::default(),
    };

    let response = state.proof_engine.prove_transaction(request).await?;
    Ok(response.transaction)
}

async fn get_k(body: Bytes) -> Result<String, (StatusCode, Json<ApiError>)> {
    use zkir::IrSource as ZkirV2;
    use midnight_transient_crypto::proofs::Zkir;

    if body.is_empty() {
        return Err((StatusCode::BAD_REQUEST, Json(ApiError {
            error: "Empty request body".to_string(),
        })));
    }

    let zkir: ZkirV2 = tagged_deserialize(&body[..]).map_err(|e| (StatusCode::BAD_REQUEST, Json(ApiError {
        error: format!("Failed to deserialize zkir: {}", e),
    })))?;

    Ok(zkir.k().to_string())
}

async fn ready(State(state): State<AppState>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    // Check if proof engine is ready
    state.proof_engine.ensure_params_available().await
        .map(|_| Json(serde_json::json!({
            "ready": true,
            "timestamp": time::OffsetDateTime::now_utc()
        })))
        .map_err(|e| (StatusCode::SERVICE_UNAVAILABLE, Json(ApiError {
            error: format!("Not ready: {}", e),
        })))
}

pub fn create_router(state: AppState) -> Router {
    Router::new()
        .route("/", get(health))
        .route("/health", get(health))
        .route("/version", get(version))
        .route("/proof-versions", get(proof_versions))
        .route("/ready", get(ready))
        .route("/fetch-params/:k", get(fetch_k))
        .route("/check", post(check))
        .route("/prove", post(prove))
        .route("/prove-tx", post(prove_tx))
        .route("/k", post(get_k))
        .layer(CorsLayer::permissive())
        .with_state(state)
}

pub async fn start_server(
    proof_engine: Arc<ProofEngine>,
    transaction_reviewer: Arc<RwLock<TransactionReviewer>>,
    port: u16,
) -> Result<()> {
    let state = AppState {
        proof_engine,
        transaction_reviewer,
    };

    let app = create_router(state);
    let addr = format!("0.0.0.0:{}", port);
    let listener = tokio::net::TcpListener::bind(&addr).await?;

    info!("HTTP server listening on {}", addr);

    axum::serve(listener, app).await?;

    Ok(())
}