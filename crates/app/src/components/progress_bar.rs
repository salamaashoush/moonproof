use dioxus::prelude::*;

use crate::state::ProvingPhase;

#[component]
pub fn ProgressBar(phase: ProvingPhase) -> Element {
    let (step, label, pct) = match &phase {
        ProvingPhase::Queued => (0, "Queued".to_string(), 10),
        ProvingPhase::FetchingSrs { k } => (1, format!("Fetching SRS (k={k})"), 30),
        ProvingPhase::Proving { elapsed_ms } => {
            let secs = elapsed_ms / 1000;
            (2, format!("Proving ({secs}s)"), 60)
        }
        ProvingPhase::Complete {
            duration_ms,
            proof_size,
        } => {
            let secs = duration_ms / 1000;
            (3, format!("Complete ({secs}s, {proof_size} bytes)"), 100)
        }
        ProvingPhase::Failed(msg) => (3, format!("Failed: {msg}"), 100),
    };

    let is_error = matches!(phase, ProvingPhase::Failed(_));
    let is_complete = matches!(phase, ProvingPhase::Complete { .. });

    let bar_class = if is_error {
        "progress-fill progress-error"
    } else if is_complete {
        "progress-fill progress-success"
    } else {
        "progress-fill progress-active"
    };

    rsx! {
        div { class: "progress-wrap",
            div { class: "progress-label", "{label}" }
            div { class: "progress-track",
                div {
                    class: "{bar_class}",
                    style: "width: {pct}%",
                }
            }
            div { class: "progress-steps",
                for i in 0..4 {
                    div {
                        class: if i <= step { "progress-step step-active" } else { "progress-step" },
                    }
                }
            }
        }
    }
}
