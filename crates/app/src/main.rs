mod components;
mod router;
mod server;
mod services;
mod state;
mod views;

use std::collections::HashMap;
use std::sync::Arc;

use dioxus::prelude::*;
use tokio::sync::{mpsc, oneshot};

use crate::router::Route;
use crate::services::persistence::Storage;
use crate::state::{
    AppState, ApprovalDecision, IncomingRequest, PendingProofRequest, RequestStatus, ServerStatus,
};

const MAIN_CSS: &str = include_str!("../assets/main.css");

fn main() {
    // Parse deep link args (OS passes moonproof://... as CLI arg)
    let args: Vec<String> = std::env::args().collect();
    let _deep_link = args.iter().find(|a| a.starts_with("moonproof://")).cloned();

    // Single-instance check: if the embedded server port is already bound,
    // another instance is running. The OS will bring its window to front
    // via the deep link — we just exit.
    let port = load_port();
    if is_port_in_use(port) {
        tracing::info!(port, "Another Moonproof instance is already running");
        // If launched via deep link, the existing instance handles it.
        // If launched manually, the user sees the existing window.
        std::process::exit(0);
    }

    dioxus::launch(App);
}

/// Load the configured port from persisted settings, or default.
fn load_port() -> u16 {
    Storage::open()
        .ok()
        .and_then(|s| s.load_settings().ok())
        .map(|s| s.server_port)
        .unwrap_or(6300)
}

/// Check if a port is already in use by attempting a TCP bind.
fn is_port_in_use(port: u16) -> bool {
    std::net::TcpListener::bind(format!("127.0.0.1:{port}")).is_err()
}

#[component]
fn App() -> Element {
    // Initialize app state
    let mut state = use_context_provider(|| {
        let mut app_state = AppState::default();

        // Load persisted settings and history
        if let Ok(storage) = Storage::open() {
            if let Ok(settings) = storage.load_settings() {
                app_state.settings = Signal::new(settings);
            }
            if let Ok(history) = storage.list_proof_entries() {
                app_state.proof_history = Signal::new(history);
            }
        }

        app_state
    });

    // Channel for incoming proof requests from the embedded server
    let approval_senders = use_hook(|| {
        Arc::new(std::sync::Mutex::new(HashMap::<
            uuid::Uuid,
            oneshot::Sender<ApprovalDecision>,
        >::new()))
    });

    // Store approval senders in context so views can access them
    let senders = approval_senders.clone();
    use_context_provider(|| senders);

    // Start embedded server and request polling coroutine
    let senders_for_coroutine = approval_senders.clone();
    use_coroutine(move |_rx: UnboundedReceiver<()>| {
        let senders = senders_for_coroutine.clone();
        async move {
            let (request_tx, mut request_rx) = mpsc::channel::<IncomingRequest>(32);
            let port = state.settings.read().server_port;

            // Initialize the ProverEngine
            let engine = match moonproof_prover::ProverEngine::from_env() {
                Ok(e) => Arc::new(e),
                Err(e) => {
                    state
                        .server_status
                        .set(ServerStatus::Error(format!("Engine init failed: {e}")));
                    return;
                }
            };

            // Spawn the embedded HTTP server
            let server_engine = engine.clone();
            tokio::spawn(async move {
                if let Err(e) = server::start_embedded_server(port, server_engine, request_tx).await
                {
                    tracing::error!("Embedded server error: {e}");
                }
            });

            state.server_status.set(ServerStatus::Running { port });

            // Poll for incoming requests from the embedded server
            while let Some(incoming) = request_rx.recv().await {
                let auto_approve = state.settings.read().auto_approve;

                let request = PendingProofRequest {
                    id: incoming.id,
                    received_at: incoming.received_at,
                    circuit_name: incoming.circuit_name,
                    circuit_k: incoming.circuit_k,
                    payload_size: incoming.payload_size,
                    status: if auto_approve {
                        RequestStatus::Approved
                    } else {
                        RequestStatus::Pending
                    },
                };

                if auto_approve {
                    // Immediately approve — send through the oneshot channel
                    let _ = incoming.approval_tx.send(ApprovalDecision::Approve);
                } else {
                    // Store the approval sender for later use by the UI
                    senders
                        .lock()
                        .unwrap()
                        .insert(incoming.id, incoming.approval_tx);
                }

                state.pending_requests.write().push(request);
            }
        }
    });

    // Provide a callback for views to approve/reject requests
    let senders_for_action = approval_senders.clone();
    use_context_provider(move || ApprovalAction {
        senders: senders_for_action.clone(),
        state: state.clone(),
    });

    rsx! {
        style { {MAIN_CSS} }
        Router::<Route> {}
    }
}

/// Shared approval action handler, provided via context.
#[derive(Clone)]
pub struct ApprovalAction {
    senders: Arc<std::sync::Mutex<HashMap<uuid::Uuid, oneshot::Sender<ApprovalDecision>>>>,
    state: AppState,
}

impl ApprovalAction {
    pub fn approve(&self, id: uuid::Uuid) {
        if let Some(tx) = self.senders.lock().unwrap().remove(&id) {
            let _ = tx.send(ApprovalDecision::Approve);
        }
        let mut signal = self.state.pending_requests;
        let mut pending = signal.write();
        if let Some(req) = pending.iter_mut().find(|r| r.id == id) {
            req.status = RequestStatus::Approved;
        }
    }

    pub fn reject(&self, id: uuid::Uuid) {
        if let Some(tx) = self.senders.lock().unwrap().remove(&id) {
            let _ = tx.send(ApprovalDecision::Reject);
        }
        let mut signal = self.state.pending_requests;
        let mut pending = signal.write();
        if let Some(req) = pending.iter_mut().find(|r| r.id == id) {
            req.status = RequestStatus::Rejected;
        }
    }
}
