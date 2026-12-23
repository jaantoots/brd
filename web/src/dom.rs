//! The few things done to the page directly: focus, scrolling, opening tabs.

use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{
    Element, HtmlElement, HtmlTextAreaElement, ScrollIntoViewOptions, ScrollLogicalPosition,
};

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::app::Pane;
use crate::mode::http;

fn by_id(id: &str) -> Option<HtmlElement> {
    document().get_element_by_id(id)?.dyn_into().ok()
}

impl Pane {
    fn id(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Item => "item",
            Self::Side => "side",
        }
    }
}

/// Once what was just opened is on the page.
pub fn focus_pane(p: Pane) {
    request_animation_frame(move || {
        if let Some(el) = by_id(p.id()) {
            let _ = el.focus();
        }
    });
}

/// With the caret after what is already there, or all of it selected to be typed over.
pub fn focus_prompt(over: bool) {
    request_animation_frame(move || {
        if let Some(t) = by_id("prompt").and_then(|e| e.dyn_into::<HtmlTextAreaElement>().ok()) {
            let _ = t.focus();
            let end = t.value().encode_utf16().count() as u32;
            let _ = t.set_selection_range(if over { 0 } else { end }, end);
        }
    });
}

pub fn prompt_focused() -> bool {
    document()
        .active_element()
        .is_some_and(|e| e.id() == "prompt")
}

/// Bring the cursor into view, moving no more than needed.
pub fn reveal(selector: &'static str) {
    request_animation_frame(move || {
        if let Ok(Some(el)) = document().query_selector(selector) {
            let o = ScrollIntoViewOptions::new();
            o.set_block(ScrollLogicalPosition::Nearest);
            el.scroll_into_view_with_scroll_into_view_options(&o);
        }
    });
}

/// Scroll the second panel when it has the focus, else the item's, else the list.
pub fn scroll_panel(pane: Pane, by: f64) {
    let side = by_id("side").filter(|_| pane == Pane::Side);
    let el = side.or_else(|| by_id("item")).or_else(|| by_id("list"));
    if let Some(el) = el {
        el.scroll_by_with_x_and_y(0.0, by * f64::from(el.client_height()) * 0.5);
    }
}

/// Which stop had the focus last, to find it again when the panel is redrawn.
static STOP: AtomicUsize = AtomicUsize::new(0);

fn stops(panel: &Element) -> Vec<HtmlElement> {
    let Ok(all) = panel.query_selector_all("[data-stop]") else {
        return vec![];
    };
    (0..all.length())
        .filter_map(|i| all.item(i)?.dyn_into().ok())
        .collect()
}

/// Move the focus among the links and buttons of a panel; scroll one that has none.
pub fn step_in(pane: Pane, by: i32) {
    let Some(el) = by_id(pane.id()) else { return };
    let stops = stops(&el);
    if stops.is_empty() {
        return el.scroll_by_with_x_and_y(0.0, f64::from(by) * 60.0);
    }
    let active = document().active_element();
    let at = (stops.iter()).position(|s| active.as_ref() == Some(s.unchecked_ref::<Element>()));
    let last = stops.len() - 1;
    let to = match at {
        Some(i) => i.saturating_add_signed(by as isize).min(last),
        None if by > 0 => 0,
        None => last,
    };
    STOP.store(to, Ordering::Relaxed);
    let _ = stops[to].focus();
}

/// Put the focus back in a panel whose focused part was just redrawn.
pub fn keep_focus(pane: Pane) {
    request_animation_frame(move || {
        let lost = document()
            .active_element()
            .is_none_or(|e| e.tag_name() == "BODY");
        let Some(el) = by_id(pane.id()).filter(|_| lost) else {
            return;
        };
        let stops = stops(&el);
        let at = STOP
            .load(Ordering::Relaxed)
            .min(stops.len().saturating_sub(1));
        let _ = stops.get(at).unwrap_or(&el).focus();
    });
}

/// Press the link or button that has the focus inside a panel. False when none has.
pub fn press_stop() -> bool {
    let el = document()
        .active_element()
        .and_then(|e| e.dyn_into::<HtmlElement>().ok());
    let el = el.filter(|e| e.has_attribute("data-stop"));
    if let Some(el) = &el {
        el.click();
    }
    el.is_some()
}

/// In a new tab. Links come from tickets and docs, so only web addresses are followed.
pub fn open_url(url: &str) {
    if let Some(url) = http(url) {
        let _ = window().open_with_url_and_target_and_features(url, "_blank", "noopener");
    }
}

pub fn to_top(id: &str) {
    if let Some(el) = by_id(id) {
        el.set_scroll_top(0);
    }
}
