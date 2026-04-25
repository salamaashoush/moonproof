use dioxus::prelude::*;

use crate::state::AppState;

#[component]
pub fn HistoryDetailView(id: String) -> Element {
    let state = use_context::<AppState>();
    let history = state.proof_history.read();

    let entry = history.iter().find(|e| e.id == id);

    match entry {
        None => rsx! {
            div { class: "page",
                div { class: "empty-state",
                    p { class: "empty-text", "Proof entry not found" }
                }
            }
        },
        Some(entry) => rsx! {
            div { class: "page",
                div { class: "page-header",
                    h1 { class: "page-title", "Proof Details" }
                    div {
                        class: if entry.status == "success" { "badge badge-success" } else { "badge badge-error" },
                        "{entry.status}"
                    }
                }

                div { class: "detail-card",
                    div { class: "detail-row",
                        span { class: "detail-label", "Circuit" }
                        span { class: "detail-value", "{entry.circuit_name}" }
                    }
                    if let Some(k) = entry.circuit_k {
                        div { class: "detail-row",
                            span { class: "detail-label", "Circuit k" }
                            span { class: "detail-value", "{k}" }
                        }
                    }
                    div { class: "detail-row",
                        span { class: "detail-label", "Duration" }
                        span { class: "detail-value", "{entry.duration_ms}ms" }
                    }
                    div { class: "detail-row",
                        span { class: "detail-label", "Proof Size" }
                        span { class: "detail-value", "{entry.proof_size} bytes" }
                    }
                    div { class: "detail-row",
                        span { class: "detail-label", "Timestamp" }
                        span { class: "detail-value", "{entry.timestamp}" }
                    }
                }

                if !entry.proof_hex.is_empty() {
                    div { class: "section",
                        h2 { class: "section-title", "Proof Data" }
                        div { class: "proof-hex", "{entry.proof_hex}" }
                    }
                }
            }
        },
    }
}
