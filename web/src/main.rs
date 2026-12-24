//! brd web UI: a client-side Leptos app over the HTTP API (see DESIGN.md "Web UI").

mod act;
mod api;
mod app;
mod dom;
mod facts;
mod groups;
mod icons;
mod input;
mod item;
mod keys;
mod line;
mod list;
mod marks;
mod md;
mod mode;
mod review;
mod settle;
mod side;
mod time;
mod undo;

use leptos::prelude::*;
use leptos_router::components::Router;
use wasm_bindgen::JsCast;

fn main() {
    let root = document()
        .get_element_by_id("root")
        .expect("#root in index.html")
        .unchecked_into();
    leptos::mount::mount_to(root, || {
        view! {
            <Router>
                <Page />
            </Router>
        }
    })
    .forget();
}

#[component]
fn Page() -> impl IntoView {
    let app = app::App::provide();
    input::listen(app);
    dom::focus_pane(app::Pane::List);
    let item = Memo::new(move |_| app.place.with(|p| p.item.is_some()));
    let side = Memo::new(move |_| item.get() && app.beside.with(Option::is_some));
    // Redrawing the part that has the focus drops it; give it back.
    Effect::new(move || {
        app.track_drawn();
        if app.mode.with_untracked(Option::is_none) {
            dom::keep_focus(app.pane.get_untracked(), move || app.unsettle());
        }
    });
    Effect::new(move || {
        let here = app.place.with(|p| p.slug.clone());
        let title = app.boards.with(|all| {
            let b = all.iter().find(|b| b.board.slug == here)?;
            Some(match b.questions {
                0 => b.board.name.clone(),
                n => format!("{n} · {}", b.board.name),
            })
        });
        document().set_title(&title.unwrap_or_else(|| "brd".into()));
    });
    let review = Memo::new(move |_| app.pr().is_some());
    // The list stays, out of sight, with its scroll.
    view! {
        <div id="panes" class:item=item class:side=side class:away=review>
            <list::List />
            {move || item.get().then(|| view! { <item::Item /> })}
            {move || side.get().then(|| view! { <side::Side /> })}
        </div>
        {move || review.get().then(|| view! { <review::Page /> })}
        <line::Foot />
    }
}
