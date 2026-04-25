use dioxus::prelude::*;

use crate::router::Route;
use crate::state::AppState;

#[component]
pub fn TabBar() -> Element {
    let state = use_context::<AppState>();
    let pending_count = state.pending_requests.read().len();

    rsx! {
        nav { class: "tab-bar",
            Link { to: Route::Dashboard, class: "tab-item",
                div { class: "tab-icon", "⌂" }
                div { class: "tab-label", "Dashboard" }
            }
            Link { to: Route::Requests, class: "tab-item",
                div { class: "tab-icon-wrap",
                    div { class: "tab-icon", "⬒" }
                    if pending_count > 0 {
                        span { class: "tab-badge", "{pending_count}" }
                    }
                }
                div { class: "tab-label", "Requests" }
            }
            Link { to: Route::History, class: "tab-item",
                div { class: "tab-icon", "◷" }
                div { class: "tab-label", "History" }
            }
            Link { to: Route::Settings, class: "tab-item",
                div { class: "tab-icon", "⚙" }
                div { class: "tab-label", "Settings" }
            }
        }
    }
}
