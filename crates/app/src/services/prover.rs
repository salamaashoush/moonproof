use dioxus::prelude::*;
use moonproof_backend::{BackendMode, ProverBackend};

use crate::state::{AppState, ProofResult, ProvingStatus};

use super::history::add_to_history;

pub async fn generate_proof(zkir: String, witness: String) {
    let mut state = use_context::<AppState>();
    let mode = *state.backend_mode.read();
    let server_url = state.server_url.read().clone();
    state.proving_status.set(ProvingStatus::Proving);

    let backend: Box<dyn ProverBackend> = match mode {
        BackendMode::Local => Box::new(
            moonproof_backend::local::LocalBackend::new()
                .expect("Failed to initialize local backend"),
        ),
        BackendMode::Remote => Box::new(moonproof_backend::remote::RemoteBackend::new(server_url)),
    };

    match backend.prove(&zkir, &witness).await {
        Ok(output) => {
            let result = ProofResult {
                proof_hex: output.proof_hex,
                duration_ms: output.duration_ms,
                k: output.k,
                proof_size: output.proof_size,
            };
            add_to_history(&result, "success");
            state.proving_status.set(ProvingStatus::Done(result));
        }
        Err(e) => {
            state
                .proving_status
                .set(ProvingStatus::Error(e.to_string()));
        }
    }
}
