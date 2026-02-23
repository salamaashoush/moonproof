use dioxus::prelude::*;

use crate::components::navbar::Navbar;
use crate::views::{
    history::HistoryView, home::HomeView, prove::ProveView, settings::SettingsView,
};

#[derive(Clone, Routable, Debug, PartialEq)]
pub enum Route {
    #[layout(AppLayout)]
    #[route("/")]
    Home,
    #[route("/prove")]
    Prove,
    #[route("/history")]
    History,
    #[route("/settings")]
    Settings,
}

#[component]
fn AppLayout() -> Element {
    rsx! {
        div { class: "app",
            Navbar {}
            div { class: "content",
                Outlet::<Route> {}
            }
        }
    }
}

#[component]
fn Home() -> Element {
    rsx! { HomeView {} }
}

#[component]
fn Prove() -> Element {
    rsx! { ProveView {} }
}

#[component]
fn History() -> Element {
    rsx! { HistoryView {} }
}

#[component]
fn Settings() -> Element {
    rsx! { SettingsView {} }
}
