use dioxus::prelude::*;

use crate::state::AppState;

#[component]
pub fn HistoryView() -> Element {
    let state = use_context::<AppState>();
    let history = state.proof_history.read();

    rsx! {
        div { class: "page",
            div { class: "page-header",
                h1 { class: "page-title", "History" }
                p { class: "page-desc", "Previous proof generation attempts." }
            }

            if history.is_empty() {
                div { class: "empty",
                    p { class: "empty-text", "No proofs generated yet." }
                }
            } else {
                div { class: "table-wrap",
                    for entry in history.iter().rev() {
                        div { key: "{entry.id}", class: "table-row",
                            div { class: "table-cell cell-id", "#{entry.id}" }
                            div { class: "table-cell cell-time", "{entry.timestamp}" }
                            div { class: "table-cell cell-k", "k={entry.circuit_k}" }
                            div { class: "table-cell cell-dur", "{entry.duration_ms}ms" }
                            div { class: "table-cell cell-size", "{entry.proof_size}B" }
                            div { class: "table-cell cell-status", "{entry.status}" }
                        }
                    }
                }
            }
        }
    }
}
