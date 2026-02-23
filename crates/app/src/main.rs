mod components;
mod router;
mod services;
mod state;
mod views;

use dioxus::prelude::*;

use crate::router::Route;
use crate::state::AppState;

const MAIN_CSS: &str = include_str!("../assets/main.css");

fn main() {
    dioxus::launch(App);
}

#[component]
fn App() -> Element {
    use_context_provider(AppState::default);

    rsx! {
        style { {MAIN_CSS} }
        Router::<Route> {}
    }
}
