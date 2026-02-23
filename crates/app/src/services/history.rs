use dioxus::prelude::*;

use crate::state::{AppState, ProofEntry, ProofResult};

pub fn add_to_history(result: &ProofResult, status: &str) {
    let mut state = use_context::<AppState>();
    let id = *state.next_id.read();
    state.next_id.set(id + 1);

    let entry = ProofEntry {
        id,
        timestamp: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        circuit_k: result.k,
        duration_ms: result.duration_ms,
        proof_size: result.proof_size,
        status: status.to_string(),
        proof_hex: result.proof_hex.clone(),
    };

    state.proof_history.write().push(entry);
}
