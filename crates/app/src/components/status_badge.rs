use dioxus::prelude::*;

use crate::state::ServerStatus;

#[component]
pub fn ServerStatusBadge(status: ServerStatus) -> Element {
    let (class, label) = match &status {
        ServerStatus::Starting => ("server-badge badge-starting", "Starting...".to_string()),
        ServerStatus::Running { port } => {
            ("server-badge badge-running", format!("Running on :{port}"))
        }
        ServerStatus::Error(msg) => ("server-badge badge-error", format!("Error: {msg}")),
    };

    rsx! {
        div { class: "{class}", "{label}" }
    }
}
