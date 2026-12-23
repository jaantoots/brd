//! Key presses: to the open prompt first, then to the registry.

use leptos::ev;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::Element;

use crate::app::{App, Pane};
use crate::dom;
use crate::keys::{self, Act};
use crate::mode::Mode;

pub fn listen(app: App) {
    let _ = window_event_listener(ev::keydown, move |e| {
        if e.is_composing() || e.meta_key() || e.alt_key() {
            return;
        }
        let handled = match app.mode.get_untracked() {
            Some(m) => prompt(app, &m, &e),
            None => !e.ctrl_key() && press(app, &e.key()),
        };
        if handled {
            e.prevent_default();
        }
    });
    // The mouse and the browser move the focus too.
    let _ = window_event_listener(ev::focusin, move |e| {
        let el = e.target().and_then(|t| t.dyn_into::<Element>().ok());
        let within = |s| (el.as_ref()).is_some_and(|e| e.closest(s).ok().flatten().is_some());
        for (s, pane) in [
            ("#list", Pane::List),
            ("#item", Pane::Item),
            ("#side", Pane::Side),
        ] {
            if within(s) && app.pane.get_untracked() != pane {
                app.pane.set(pane);
            }
        }
    });
}

fn press(app: App, key: &str) -> bool {
    if app.going.get_untracked() {
        if key == "Shift" {
            return false;
        }
        app.going.set(false);
        let chord = format!("g {key}");
        match keys::find(&chord) {
            _ if key == "Escape" => {}
            Some(k) => app.run(k.act, &chord),
            None => app.say(format!("{chord} goes nowhere")),
        }
        return true;
    }
    let Some(k) = keys::find(key) else {
        return false;
    };
    let pane = app.pane.get_untracked();
    if pane != Pane::List {
        match k.act {
            Act::Down => dom::step_in(pane, 1),
            Act::Up => dom::step_in(pane, -1),
            Act::Open | Act::Move if dom::press_stop() => {}
            _ => app.run(k.act, key),
        }
    } else {
        app.run(k.act, key);
    }
    true
}

/// Whether the prompt took the key; the rest is typing.
fn prompt(app: App, m: &Mode, e: &ev::KeyboardEvent) -> bool {
    let typed = m.typed();
    let step = |by: isize| {
        let n = untrack(|| app.choices()).len() as isize;
        if n > 0 {
            (app.hot).update(|h| *h = (*h as isize + by).rem_euclid(n) as usize);
            dom::reveal(".choice.hot");
        }
        true
    };
    let key = e.key();
    match key.as_str() {
        "Escape" => {
            if *m == Mode::Filter {
                app.set_filter(String::new());
            }
            app.leave();
            return true;
        }
        "Enter" if e.shift_key() && matches!(m, Mode::Comment(_)) => return false,
        "Enter" => {
            app.submit();
            return true;
        }
        "ArrowDown" => return step(1),
        "ArrowUp" => return step(-1),
        "Tab" => return step(if e.shift_key() { -1 } else { 1 }),
        "n" if e.ctrl_key() => return step(1),
        "p" if e.ctrl_key() => return step(-1),
        "ArrowRight" if !typed => return step(1),
        "ArrowLeft" if !typed => return step(-1),
        _ if e.ctrl_key() => return false,
        _ => {}
    }
    let digit = key.chars().all(|c| c.is_ascii_digit());
    if !typed || (digit && matches!(m, Mode::Assign(_))) {
        if let Some(c) = (untrack(|| app.choices()).into_iter()).find(|c| c.key == key) {
            app.choose(c.pick);
            return true;
        }
        if !typed {
            return match key.as_str() {
                "j" | "l" => step(1),
                "k" | "h" => step(-1),
                _ => true,
            };
        }
    }
    // The prompt lost the focus to a click: give it back rather than drop the letter.
    if !dom::prompt_focused() && key.chars().count() == 1 {
        app.typed(app.text.get_untracked() + &key);
        dom::focus_prompt(false);
        return true;
    }
    false
}
