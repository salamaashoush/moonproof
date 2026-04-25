// Proof execution helpers.
//
// These are used within Dioxus component context (via signals).
// The actual proof generation happens in the embedded server's interceptor.
// This module provides utilities for managing state from within components.

use crate::state::ProofEntry;

/// Create a new proof history entry.
pub fn create_proof_entry(
    circuit_name: &str,
    circuit_k: Option<u8>,
    duration_ms: u64,
    proof_size: usize,
    proof_hex: &str,
    status: &str,
) -> ProofEntry {
    ProofEntry {
        id: uuid::Uuid::new_v4().to_string(),
        timestamp: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        circuit_name: circuit_name.to_string(),
        circuit_k,
        duration_ms,
        proof_size,
        status: status.to_string(),
        proof_hex: proof_hex.to_string(),
    }
}
