use dioxus::prelude::*;

use crate::state::PendingProofRequest;

#[component]
pub fn ApprovalSheet(
    request: PendingProofRequest,
    on_approve: EventHandler<uuid::Uuid>,
    on_reject: EventHandler<uuid::Uuid>,
) -> Element {
    let id = request.id;

    rsx! {
        div { class: "approval-sheet",
            div { class: "approval-header",
                h2 { class: "approval-title", "Proof Request" }
                span { class: "approval-id", "{id}" }
            }

            div { class: "approval-details",
                div { class: "detail-row",
                    span { class: "detail-label", "Circuit" }
                    span { class: "detail-value", "{request.circuit_name}" }
                }
                div { class: "detail-row",
                    span { class: "detail-label", "Payload" }
                    span { class: "detail-value", "{request.payload_size} bytes" }
                }
                if let Some(k) = request.circuit_k {
                    div { class: "detail-row",
                        span { class: "detail-label", "Circuit k" }
                        span { class: "detail-value", "{k}" }
                    }
                }
                div { class: "detail-row",
                    span { class: "detail-label", "Received" }
                    span { class: "detail-value",
                        {request.received_at.format("%Y-%m-%d %H:%M:%S").to_string()}
                    }
                }
            }

            div { class: "approval-actions",
                button {
                    class: "btn-approve",
                    onclick: move |_| on_approve.call(id),
                    "Approve"
                }
                button {
                    class: "btn-reject",
                    onclick: move |_| on_reject.call(id),
                    "Reject"
                }
            }
        }
    }
}
