use dioxus::prelude::*;

use crate::router::Route;

#[component]
pub fn Navbar() -> Element {
    rsx! {
        div { class: "nav",
            div { class: "nav-left",
                Link { to: Route::Home, class: "nav-brand",
                    "Midnight Proof"
                }
            }
            div { class: "nav-right",
                Link { to: Route::Home, class: "nav-link", "Home" }
                Link { to: Route::Prove, class: "nav-link", "Prove" }
                Link { to: Route::History, class: "nav-link", "History" }
                Link { to: Route::Settings, class: "nav-link", "Settings" }
            }
        }
    }
}
