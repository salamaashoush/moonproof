//! Intercepted `/prove` handler that requires user approval before generating proofs.
//!
//! The handler deserializes the Midnight binary payload, extracts circuit metadata,
//! sends a request to the Dioxus UI via mpsc channel, then blocks on a oneshot channel
//! waiting for the user's approval decision.

use axum::{body::Bytes, extract::State, http::StatusCode, response::IntoResponse};
use chrono::Utc;
use moonproof_prover::{
    tagged_deserialize, tagged_serialize, Fr, Proof, ProofPreimageVersioned, ProofVersioned,
    ProverEngine, ProvingKeyMaterial,
};
use tokio::sync::oneshot;
use tracing::{error, info};
use uuid::Uuid;

use super::handlers::EmbeddedState;
use crate::state::{ApprovalDecision, IncomingRequest};

/// POST /prove — Generate a proof with user approval.
///
/// Flow:
/// 1. Deserialize binary payload (ProofPreimageVersioned + optional key material)
/// 2. Extract circuit metadata (key location, payload size)
/// 3. Send request to Dioxus UI via mpsc channel
/// 4. Wait for user approval via oneshot channel
/// 5. On approve: generate proof using ProverEngine
/// 6. On reject: return HTTP 403
pub async fn prove_with_approval(
    State(state): State<EmbeddedState>,
    body: Bytes,
) -> impl IntoResponse {
    // Parse the binary payload to extract metadata
    let parsed = tagged_deserialize::<(
        ProofPreimageVersioned,
        Option<ProvingKeyMaterial>,
        Option<Fr>,
    )>(&body[..]);

    let (ppi_versioned, _proving_key_material, _binding_input) = match parsed {
        Ok(v) => v,
        Err(e) => {
            return (StatusCode::BAD_REQUEST, format!("Invalid payload: {e}")).into_response();
        }
    };

    // Extract circuit metadata for UI display
    let circuit_name = format!("{:?}", ppi_versioned.key_location());

    // Create approval channel
    let (approval_tx, approval_rx) = oneshot::channel();

    let request_id = Uuid::new_v4();
    let incoming = IncomingRequest {
        id: request_id,
        received_at: Utc::now(),
        circuit_name: circuit_name.clone(),
        circuit_k: None, // Could parse from preimage, but expensive — will be known after proving
        payload_size: body.len(),
        raw_payload: body.to_vec(),
        approval_tx,
    };

    // Send to Dioxus UI
    if state.request_tx.send(incoming).await.is_err() {
        error!("Failed to send proof request to UI — channel closed");
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "App UI not available".to_string(),
        )
            .into_response();
    }

    info!(id = %request_id, circuit = %circuit_name, "Proof request queued, waiting for approval");

    // Wait for user decision (blocks until user approves/rejects or timeout)
    let decision = match approval_rx.await {
        Ok(decision) => decision,
        Err(_) => {
            // Channel dropped — user closed the request or app is shutting down
            return (
                StatusCode::REQUEST_TIMEOUT,
                "Request cancelled or timed out".to_string(),
            )
                .into_response();
        }
    };

    match decision {
        ApprovalDecision::Reject => {
            info!(id = %request_id, "Proof request rejected by user");
            return (
                StatusCode::FORBIDDEN,
                "Request rejected by user".to_string(),
            )
                .into_response();
        }
        ApprovalDecision::Approve => {
            info!(id = %request_id, "Proof request approved, starting proof generation");
        }
    }

    // Re-parse the full payload for proving (we need the original types)
    let (ppi_versioned, proving_key_material, binding_input) = match tagged_deserialize::<(
        ProofPreimageVersioned,
        Option<ProvingKeyMaterial>,
        Option<Fr>,
    )>(&body[..])
    {
        Ok(v) => v,
        Err(e) => {
            return (StatusCode::BAD_REQUEST, format!("{e}")).into_response();
        }
    };

    let preimage = ppi_versioned.inner().clone();
    let engine = state.engine.clone();

    // Run proof generation on a blocking task
    let handle = tokio::runtime::Handle::current();
    match tokio::task::spawn_blocking(move || {
        handle.block_on(engine.prove_preimage(&preimage, proving_key_material, binding_input))
    })
    .await
    {
        Ok(Ok(result)) => {
            let proof_versioned = ProofVersioned::V2(Proof(result.proof));
            let mut response = Vec::new();
            match tagged_serialize(&proof_versioned, &mut response) {
                Ok(()) => {
                    info!(
                        id = %request_id,
                        duration_ms = result.duration_ms,
                        proof_size = response.len(),
                        "Proof generated successfully"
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
            error!(id = %request_id, "Prove failed: {e}");
            (StatusCode::BAD_REQUEST, format!("{e}")).into_response()
        }
        Err(e) => {
            error!(id = %request_id, "Task join error: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, format!("{e}")).into_response()
        }
    }
}
