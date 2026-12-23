//! brd web UI: a client-side Leptos app over the HTTP API (see DESIGN.md "Web UI").

mod api;
mod components;
mod format;
mod lane_layout;
mod toast;
mod util;
mod views;

use leptos::prelude::*;
use leptos_router::components::{ParentRoute, Route, Router, Routes};
use leptos_router::path;
use wasm_bindgen::JsCast;

use toast::Toasts;
use views::board::BoardView;
use views::boards::Boards;
use views::item::ItemPanel;
use views::settings::BoardSettings;

fn main() {
    api::start_events();
    let root = document()
        .get_element_by_id("root")
        .expect("#root in index.html")
        .unchecked_into();
    leptos::mount::mount_to(root, App).forget();
}

#[component]
fn App() -> impl IntoView {
    view! {
        <Router>
            <Routes fallback=NotFound>
                <Route path=path!("/") view=Boards />
                <ParentRoute path=path!("/b/:slug") view=BoardView>
                    <Route path=path!("") view=|| () />
                    <Route path=path!("i/:id") view=ItemPanel />
                    <Route path=path!("settings") view=BoardSettings />
                </ParentRoute>
            </Routes>
        </Router>
        <Toasts />
    }
}

#[component]
fn NotFound() -> impl IntoView {
    view! {
        <div class="empty">
            <p>"Not found."</p>
            <a href="/">"Boards"</a>
        </div>
    }
}
