use dioxus::prelude::*;

use crate::components::approval_sheet::ApprovalSheet;
use crate::components::progress_bar::ProgressBar;
use crate::state::{AppState, RequestStatus};
use crate::ApprovalAction;

#[component]
pub fn RequestDetailView(id: String) -> Element {
    let state = use_context::<AppState>();
    let action = use_context::<ApprovalAction>();
    let pending = state.pending_requests.read();

    let request = pending.iter().find(|r| r.id.to_string() == id);

    match request {
        None => rsx! {
            div { class: "page",
                div { class: "empty-state",
                    p { class: "empty-text", "Request not found" }
                }
            }
        },
        Some(request) => {
            let request = request.clone();
            let status = request.status.clone();

            match status {
                RequestStatus::Pending => {
                    let action_approve = action.clone();
                    let action_reject = action.clone();
                    rsx! {
                        div { class: "page",
                            ApprovalSheet {
                                request: request.clone(),
                                on_approve: move |id: uuid::Uuid| {
                                    action_approve.approve(id);
                                },
                                on_reject: move |id: uuid::Uuid| {
                                    action_reject.reject(id);
                                },
                            }
                        }
                    }
                }
                RequestStatus::Approved | RequestStatus::Proving(_) => {
                    let phase = match &status {
                        RequestStatus::Proving(p) => p.clone(),
                        _ => crate::state::ProvingPhase::Queued,
                    };
                    rsx! {
                        div { class: "page",
                            div { class: "page-header",
                                h1 { class: "page-title", "Generating Proof" }
                                p { class: "page-desc", "{request.circuit_name}" }
                            }
                            ProgressBar { phase }
                        }
                    }
                }
                RequestStatus::Complete => rsx! {
                    div { class: "page",
                        div { class: "result-box",
                            div { class: "result-header", "Proof Generated" }
                            p { class: "page-desc", "The proof has been generated and returned to the dApp." }
                        }
                    }
                },
                RequestStatus::Rejected => rsx! {
                    div { class: "page",
                        div { class: "error-box",
                            div { class: "error-header", "Rejected" }
                            p { class: "error-text", "This proof request was rejected." }
                        }
                    }
                },
                RequestStatus::Failed(msg) => rsx! {
                    div { class: "page",
                        div { class: "error-box",
                            div { class: "error-header", "Failed" }
                            p { class: "error-text", "{msg}" }
                        }
                    }
                },
            }
        }
    }
}
