use dioxus::prelude::*;

use crate::state::{AppState, BackendMode};

#[component]
pub fn SettingsView() -> Element {
    let mut state = use_context::<AppState>();
    let settings = state.settings.read().clone();
    let mut health_msg = use_signal(|| Option::<String>::None);

    let current_mode = settings.backend_mode.clone();

    let on_health_check = move |_| {
        let url = state.settings.read().remote_url.clone();
        spawn(async move {
            let client = reqwest::Client::new();
            match client
                .get(format!("{url}/health"))
                .timeout(std::time::Duration::from_secs(5))
                .send()
                .await
            {
                Ok(resp) => {
                    let status = resp.status();
                    let body = resp.text().await.unwrap_or_default();
                    health_msg.set(Some(format!("{status}: {body}")));
                }
                Err(e) => health_msg.set(Some(format!("Error: {e}"))),
            }
        });
    };

    rsx! {
        div { class: "page",
            div { class: "page-header",
                h1 { class: "page-title", "Settings" }
                p { class: "page-desc", "Configure proof generation." }
            }

            div { class: "section",
                h2 { class: "section-title", "Server Port" }
                div { class: "detail-row",
                    span { class: "detail-label", "The embedded proof server listens on this port." }
                }
                input {
                    class: "text-input",
                    r#type: "number",
                    value: "{settings.server_port}",
                    oninput: move |e| {
                        if let Ok(port) = e.value().parse::<u16>() {
                            state.settings.write().server_port = port;
                        }
                    },
                }
                p { class: "hint", "Requires restart to take effect." }
            }

            div { class: "section",
                h2 { class: "section-title", "Backend Mode" }
                div { class: "option-group",
                    div {
                        class: if current_mode == BackendMode::Local { "option option-active" } else { "option" },
                        onclick: move |_| {
                            state.settings.write().backend_mode = BackendMode::Local;
                        },
                        div { class: "option-title", "Local" }
                        div { class: "option-desc", "Generate proofs on this device using the Rust prover" }
                    }
                    div {
                        class: if current_mode == BackendMode::Remote { "option option-active" } else { "option" },
                        onclick: move |_| {
                            state.settings.write().backend_mode = BackendMode::Remote;
                        },
                        div { class: "option-title", "Remote" }
                        div { class: "option-desc", "Forward proof requests to a remote server" }
                    }
                }
            }

            if current_mode == BackendMode::Remote {
                div { class: "section",
                    h2 { class: "section-title", "Remote Server URL" }
                    div { class: "input-row",
                        input {
                            class: "text-input",
                            r#type: "text",
                            value: "{settings.remote_url}",
                            oninput: move |e| {
                                state.settings.write().remote_url = e.value();
                            },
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

            if current_mode == BackendMode::Local {
                div { class: "section",
                    h2 { class: "section-title", "SRS Directory" }
                    input {
                        class: "text-input",
                        r#type: "text",
                        value: "{settings.srs_dir}",
                        oninput: move |e| {
                            state.settings.write().srs_dir = e.value();
                        },
                    }
                    p { class: "hint", "Path to structured reference string files. Downloaded automatically on first use." }
                }
            }

            div { class: "section",
                h2 { class: "section-title", "Auto-Approve" }
                div {
                    class: if settings.auto_approve { "option option-active" } else { "option" },
                    onclick: move |_| {
                        let current = state.settings.read().auto_approve;
                        state.settings.write().auto_approve = !current;
                    },
                    div { class: "option-title",
                        if settings.auto_approve { "Enabled" } else { "Disabled" }
                    }
                    div { class: "option-desc",
                        "Automatically approve incoming proof requests without manual review."
                    }
                }
            }

            div { class: "section",
                h2 { class: "section-title", "Storage" }
                div { class: "actions",
                    button {
                        class: "btn-outline",
                        onclick: move |_| {
                            state.proof_history.write().clear();
                        },
                        "Clear History"
                    }
                }
            }
        }
    }
}
