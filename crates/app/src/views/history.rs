use dioxus::prelude::*;

use crate::router::Route;
use crate::state::AppState;

#[component]
pub fn HistoryView() -> Element {
    let state = use_context::<AppState>();
    let history = state.proof_history.read();
    let nav = navigator();

    rsx! {
        div { class: "page",
            div { class: "page-header",
                h1 { class: "page-title", "History" }
                p { class: "page-desc", "Completed proof generation history." }
            }

            if history.is_empty() {
                div { class: "empty-state",
                    div { class: "empty-icon", "◷" }
                    p { class: "empty-text", "No proofs generated yet" }
                }
            } else {
                div { class: "history-list",
                    for entry in history.iter() {
                        div {
                            key: "{entry.id}",
                            class: "history-row",
                            onclick: {
                                let id = entry.id.clone();
                                move |_| {
                                    nav.push(Route::HistoryDetail { id: id.clone() });
                                }
                            },
                            div { class: "history-circuit", "{entry.circuit_name}" }
                            div { class: "history-meta",
                                span { class: "history-time", "{entry.timestamp}" }
                                if let Some(k) = entry.circuit_k {
                                    span { class: "history-k", "k={k}" }
                                }
                                span { class: "history-dur", "{entry.duration_ms}ms" }
                                span { class: "history-size", "{entry.proof_size}B" }
                            }
                            div {
                                class: if entry.status == "success" { "badge badge-success" } else { "badge badge-error" },
                                "{entry.status}"
                            }
                        }
                    }
                }
            }
        }
    }
}
