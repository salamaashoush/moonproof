use dioxus::prelude::*;

use crate::components::progress_bar::ProgressBar;
use crate::components::status_badge::ServerStatusBadge;
use crate::router::Route;
use crate::state::AppState;

#[component]
pub fn DashboardView() -> Element {
    let state = use_context::<AppState>();
    let history = state.proof_history.read();
    let pending = state.pending_requests.read();
    let active = state.active_jobs.read();
    let settings = state.settings.read();
    let server_status = state.server_status.read().clone();
    let proof_count = history.len();
    let pending_count = pending.len();

    rsx! {
        div { class: "page",
            div { class: "page-header",
                h1 { class: "page-title", "Moonproof" }
                p { class: "page-desc", "ZK proof generation for the Midnight blockchain" }
            }

            ServerStatusBadge { status: server_status }

            div { class: "cards",
                div { class: "card",
                    div { class: "card-label", "BACKEND" }
                    div { class: "card-value", "{settings.backend_mode}" }
                }
                div { class: "card",
                    div { class: "card-label", "PROOFS" }
                    div { class: "card-value", "{proof_count}" }
                }
                div { class: "card",
                    div { class: "card-label", "PENDING" }
                    div { class: "card-value card-accent", "{pending_count}" }
                }
            }

            if !active.is_empty() {
                div { class: "section",
                    h2 { class: "section-title", "Active Jobs" }
                    for job in active.iter() {
                        div { class: "active-job",
                            div { class: "active-job-id", "{job.request_id}" }
                            ProgressBar { phase: job.phase.clone() }
                        }
                    }
                }
            }

            if pending_count > 0 {
                div { class: "section",
                    Link { to: Route::Requests, class: "btn-primary",
                        {format!("View {pending_count} pending request{}", if pending_count != 1 { "s" } else { "" })}
                    }
                }
            }
        }
    }
}
