use dioxus::prelude::*;

use crate::router::Route;
use crate::state::AppState;

#[component]
pub fn HomeView() -> Element {
    let state = use_context::<AppState>();
    let mode = state.backend_mode.read();
    let history = state.proof_history.read();
    let count = history.len();

    rsx! {
        div { class: "page",
            div { class: "page-header",
                h1 { class: "page-title", "Dashboard" }
                p { class: "page-desc", "ZK proof generation for the Midnight blockchain." }
            }

            div { class: "cards",
                div { class: "card",
                    div { class: "card-label", "BACKEND" }
                    div { class: "card-value", "{mode}" }
                }
                div { class: "card",
                    div { class: "card-label", "PROOFS" }
                    div { class: "card-value", "{count}" }
                }
                div { class: "card",
                    div { class: "card-label", "STATUS" }
                    div { class: "card-value", "Ready" }
                }
            }

            div { class: "actions",
                Link { to: Route::Prove, class: "btn-primary", "Generate Proof" }
                Link { to: Route::Settings, class: "btn-outline", "Settings" }
            }
        }
    }
}
