use dioxus::prelude::*;

use crate::services::prover::generate_proof;
use crate::state::{AppState, ProvingStatus};

#[component]
pub fn ProveView() -> Element {
    let state = use_context::<AppState>();
    let mut zkir_input = use_signal(String::new);
    let mut witness_input = use_signal(String::new);
    let status = state.proving_status.read().clone();

    let on_prove = move |_| {
        let zkir = zkir_input.read().clone();
        let witness = witness_input.read().clone();
        if zkir.trim().is_empty() || witness.trim().is_empty() {
            return;
        }
        spawn(async move {
            generate_proof(zkir, witness).await;
        });
    };

    rsx! {
        div { class: "page",
            div { class: "page-header",
                h1 { class: "page-title", "Generate Proof" }
                p { class: "page-desc", "Provide ZKIR and witness JSON to generate a zero-knowledge proof." }
            }

            div { class: "form-section",
                div { class: "field",
                    label { class: "field-label", "ZKIR JSON" }
                    textarea {
                        class: "textarea",
                        placeholder: "Paste ZKIR JSON here...",
                        rows: 8,
                        value: "{zkir_input}",
                        oninput: move |e| zkir_input.set(e.value()),
                    }
                }

                div { class: "field",
                    label { class: "field-label", "Witness JSON" }
                    textarea {
                        class: "textarea",
                        placeholder: "Paste witness JSON here...",
                        rows: 8,
                        value: "{witness_input}",
                        oninput: move |e| witness_input.set(e.value()),
                    }
                }
            }

            match &status {
                ProvingStatus::Idle => rsx! {
                    div { class: "actions",
                        button { class: "btn-primary", onclick: on_prove, "Generate Proof" }
                    }
                },
                ProvingStatus::Proving => rsx! {
                    div { class: "status-box",
                        p { class: "status-text", "Generating proof..." }
                    }
                },
                ProvingStatus::Done(result) => rsx! {
                    div { class: "result-box",
                        div { class: "result-header", "Proof Generated" }
                        div { class: "result-stats",
                            div { class: "stat",
                                span { class: "stat-label", "Circuit k" }
                                span { class: "stat-value", "{result.k}" }
                            }
                            div { class: "stat",
                                span { class: "stat-label", "Duration" }
                                span { class: "stat-value", "{result.duration_ms}ms" }
                            }
                            div { class: "stat",
                                span { class: "stat-label", "Proof size" }
                                span { class: "stat-value", "{result.proof_size}B" }
                            }
                        }
                        div { class: "field",
                            label { class: "field-label", "Proof (hex)" }
                            textarea {
                                class: "textarea",
                                readonly: true,
                                rows: 3,
                                value: "{result.proof_hex}",
                            }
                        }
                        div { class: "actions",
                            button { class: "btn-primary", onclick: on_prove, "Prove Again" }
                        }
                    }
                },
                ProvingStatus::Error(msg) => rsx! {
                    div { class: "error-box",
                        div { class: "error-header", "Error" }
                        p { class: "error-text", "{msg}" }
                        div { class: "actions",
                            button { class: "btn-primary", onclick: on_prove, "Retry" }
                        }
                    }
                },
            }
        }
    }
}
