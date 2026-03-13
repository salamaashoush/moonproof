use dioxus::prelude::*;
use moonproof_backend::{BackendMode, ProverBackend};

use crate::state::AppState;

#[component]
pub fn SettingsView() -> Element {
    let state = use_context::<AppState>();
    let mut mode = state.backend_mode;
    let mut server_url = state.server_url;
    let mut srs_dir = state.srs_dir;
    let mut health_msg = use_signal(|| Option::<String>::None);

    let current_mode = *mode.read();

    let on_health_check = move |_| {
        let url = server_url.read().clone();
        spawn(async move {
            let backend = moonproof_backend::remote::RemoteBackend::new(url);
            match backend.health().await {
                Ok(h) => health_msg.set(Some(format!(
                    "{}: {}",
                    if h.healthy { "Healthy" } else { "Unhealthy" },
                    h.message
                ))),
                Err(e) => health_msg.set(Some(format!("Error: {e}"))),
            }
        });
    };

    rsx! {
        div { class: "page",
            div { class: "page-header",
                h1 { class: "page-title", "Settings" }
                p { class: "page-desc", "Configure the proving backend." }
            }

            div { class: "section",
                h2 { class: "section-title", "Backend Mode" }
                div { class: "option-group",
                    div {
                        class: if current_mode == BackendMode::Local { "option option-active" } else { "option" },
                        onclick: move |_| mode.set(BackendMode::Local),
                        div { class: "option-title", "Local" }
                        div { class: "option-desc", "In-process proving using native Rust" }
                    }
                    div {
                        class: if current_mode == BackendMode::Remote { "option option-active" } else { "option" },
                        onclick: move |_| mode.set(BackendMode::Remote),
                        div { class: "option-title", "Remote" }
                        div { class: "option-desc", "Connect to a proof server" }
                    }
                }
            }

            if current_mode == BackendMode::Local {
                div { class: "section",
                    h2 { class: "section-title", "SRS Directory" }
                    input {
                        class: "text-input",
                        r#type: "text",
                        value: "{srs_dir}",
                        oninput: move |e| srs_dir.set(e.value()),
                    }
                    p { class: "hint", "Path to structured reference string files." }
                }
            }

            if current_mode == BackendMode::Remote {
                div { class: "section",
                    h2 { class: "section-title", "Proof Server" }
                    div { class: "input-row",
                        input {
                            class: "text-input",
                            r#type: "text",
                            value: "{server_url}",
                            oninput: move |e| server_url.set(e.value()),
                        }
                        button {
                            class: "btn-outline",
                            onclick: on_health_check,
                            "Check"
                        }
                    }
                    if let Some(msg) = health_msg.read().as_ref() {
                        p { class: "hint", "{msg}" }
                    }
                }
            }
        }
    }
}
