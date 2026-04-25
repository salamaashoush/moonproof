use dioxus::prelude::*;

use super::proof_request::PendingProofRequest;
use super::proving_job::ProvingJob;
use super::settings::{AppSettings, ProofEntry, ServerStatus};

#[derive(Clone)]
pub struct AppState {
    pub pending_requests: Signal<Vec<PendingProofRequest>>,
    pub active_jobs: Signal<Vec<ProvingJob>>,
    pub proof_history: Signal<Vec<ProofEntry>>,
    pub settings: Signal<AppSettings>,
    pub server_status: Signal<ServerStatus>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            pending_requests: Signal::new(Vec::new()),
            active_jobs: Signal::new(Vec::new()),
            proof_history: Signal::new(Vec::new()),
            settings: Signal::new(AppSettings::default()),
            server_status: Signal::new(ServerStatus::Starting),
        }
    }
}
