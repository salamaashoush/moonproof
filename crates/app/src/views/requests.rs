use dioxus::prelude::*;

use crate::components::proof_card::ProofCard;
use crate::router::Route;
use crate::state::AppState;

#[component]
pub fn RequestsView() -> Element {
    let state = use_context::<AppState>();
    let pending = state.pending_requests.read();
    let nav = navigator();

    rsx! {
        div { class: "page",
            div { class: "page-header",
                h1 { class: "page-title", "Proof Requests" }
                p { class: "page-desc", "Incoming proof generation requests from dApps." }
            }

            if pending.is_empty() {
                div { class: "empty-state",
                    div { class: "empty-icon", "⬒" }
                    p { class: "empty-text", "No pending requests" }
                    p { class: "empty-hint",
                        "Requests will appear here when a dApp sends a proof request to your Moonproof server."
                    }
                }
            } else {
                div { class: "request-list",
                    for request in pending.iter() {
                        ProofCard {
                            key: "{request.id}",
                            request: request.clone(),
                            onclick: move |id: uuid::Uuid| {
                                nav.push(Route::RequestDetail { id: id.to_string() });
                            },
                        }
                    }
                }
            }
        }
    }
}
