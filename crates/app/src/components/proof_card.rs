use dioxus::prelude::*;

use crate::state::PendingProofRequest;

#[component]
pub fn ProofCard(request: PendingProofRequest, onclick: EventHandler<uuid::Uuid>) -> Element {
    let time_ago = request.received_at.format("%H:%M:%S").to_string();

    let status_class = match &request.status {
        crate::state::RequestStatus::Pending => "badge-pending",
        crate::state::RequestStatus::Approved => "badge-approved",
        crate::state::RequestStatus::Proving(_) => "badge-proving",
        crate::state::RequestStatus::Complete => "badge-success",
        crate::state::RequestStatus::Rejected => "badge-rejected",
        crate::state::RequestStatus::Failed(_) => "badge-error",
    };

    let status_text = match &request.status {
        crate::state::RequestStatus::Pending => "Pending",
        crate::state::RequestStatus::Approved => "Approved",
        crate::state::RequestStatus::Proving(_) => "Proving",
        crate::state::RequestStatus::Complete => "Complete",
        crate::state::RequestStatus::Rejected => "Rejected",
        crate::state::RequestStatus::Failed(_) => "Failed",
    };

    let id = request.id;

    rsx! {
        div {
            class: "proof-card",
            onclick: move |_| onclick.call(id),
            div { class: "proof-card-header",
                div { class: "proof-card-circuit", "{request.circuit_name}" }
                span { class: "badge {status_class}", "{status_text}" }
            }
            div { class: "proof-card-meta",
                span { class: "proof-card-time", "{time_ago}" }
                span { class: "proof-card-size", "{request.payload_size} bytes" }
                if let Some(k) = request.circuit_k {
                    span { class: "proof-card-k", "k={k}" }
                }
            }
        }
    }
}
