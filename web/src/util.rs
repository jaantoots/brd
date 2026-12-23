//! Small DOM helpers.

use leptos::ev;
use leptos::html::{ElementType, Textarea};
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Element, EventTarget, HtmlElement, HtmlTextAreaElement};

/// Whether the event comes from an element matching `selector`, or from inside one.
pub fn within(target: Option<EventTarget>, selector: &str) -> bool {
    target
        .and_then(|t| t.dyn_into::<Element>().ok())
        .and_then(|el| el.closest(selector).ok().flatten())
        .is_some()
}

/// Listen for key presses on the window while the current view is mounted.
pub fn on_window_key(f: impl Fn(ev::KeyboardEvent) + 'static) {
    let handle = window_event_listener(ev::keydown, f);
    on_cleanup(move || handle.remove());
}

/// Run `close` on Escape, unless it was pressed in a form field.
pub fn on_escape(close: impl Fn() + 'static) {
    on_window_key(move |e| {
        if e.key() == "Escape" && !within(e.target(), "input, textarea, select") {
            close();
        }
    });
}

/// Focus the element once it is on the page.
pub fn focus_on_mount<E>(node: NodeRef<E>)
where
    E: ElementType,
    E::Output: JsCast + Clone + AsRef<HtmlElement> + 'static,
{
    node.on_load(|el| {
        request_animation_frame(move || {
            let _ = AsRef::<HtmlElement>::as_ref(&el).focus();
        });
    });
}

pub fn autosize_on_mount(node: NodeRef<Textarea>) {
    node.on_load(|el| request_animation_frame(move || autosize(&el)));
}

/// Fit a textarea's height to its content.
pub fn autosize(el: &HtmlTextAreaElement) {
    if !el.is_connected() {
        return;
    }
    if el.scroll_height() == 0 {
        // not laid out yet
        let el = el.clone();
        return request_animation_frame(move || autosize(&el));
    }
    let style = web_sys::HtmlElement::style(el);
    let _ = style.set_property("height", "auto");
    let _ = style.set_property("height", &format!("{}px", el.scroll_height()));
}
