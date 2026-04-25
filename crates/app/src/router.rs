use dioxus::prelude::*;

use crate::components::tab_bar::TabBar;
use crate::views::{
    dashboard::DashboardView, history::HistoryView, history_detail::HistoryDetailView,
    request_detail::RequestDetailView, requests::RequestsView, settings::SettingsView,
};

#[derive(Clone, Routable, Debug, PartialEq)]
pub enum Route {
    #[layout(AppLayout)]
    #[route("/")]
    Dashboard,
    #[route("/requests")]
    Requests,
    #[route("/requests/:id")]
    RequestDetail { id: String },
    #[route("/history")]
    History,
    #[route("/history/:id")]
    HistoryDetail { id: String },
    #[route("/settings")]
    Settings,
}

#[component]
fn AppLayout() -> Element {
    rsx! {
        div { class: "app",
            div { class: "app-header",
                span { class: "app-brand", "Moonproof" }
            }
            div { class: "content",
                Outlet::<Route> {}
            }
            TabBar {}
        }
    }
}

#[component]
fn Dashboard() -> Element {
    rsx! { DashboardView {} }
}

#[component]
fn Requests() -> Element {
    rsx! { RequestsView {} }
}

#[component]
fn RequestDetail(id: String) -> Element {
    rsx! { RequestDetailView { id } }
}

#[component]
fn History() -> Element {
    rsx! { HistoryView {} }
}

#[component]
fn HistoryDetail(id: String) -> Element {
    rsx! { HistoryDetailView { id } }
}

#[component]
fn Settings() -> Element {
    rsx! { SettingsView {} }
}
