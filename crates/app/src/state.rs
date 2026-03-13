use dioxus::prelude::*;
use moonproof_backend::BackendMode;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq)]
pub enum ProvingStatus {
    Idle,
    Proving,
    Done(ProofResult),
    Error(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProofResult {
    pub proof_hex: String,
    pub duration_ms: u64,
    pub k: u32,
    pub proof_size: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProofEntry {
    pub id: usize,
    pub timestamp: String,
    pub circuit_k: u32,
    pub duration_ms: u64,
    pub proof_size: usize,
    pub status: String,
    pub proof_hex: String,
}

#[derive(Clone)]
pub struct AppState {
    pub backend_mode: Signal<BackendMode>,
    pub server_url: Signal<String>,
    pub srs_dir: Signal<String>,
    pub proving_status: Signal<ProvingStatus>,
    pub proof_history: Signal<Vec<ProofEntry>>,
    pub next_id: Signal<usize>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            backend_mode: Signal::new(BackendMode::Local),
            server_url: Signal::new("http://localhost:6300".to_string()),
            srs_dir: Signal::new("./srs".to_string()),
            proving_status: Signal::new(ProvingStatus::Idle),
            proof_history: Signal::new(Vec::new()),
            next_id: Signal::new(1),
        }
    }
}
