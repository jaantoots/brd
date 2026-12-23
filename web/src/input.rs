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
            None => !e.ctrl_key() && press(app, &name(&e), e.repeat()),
        };
        if handled {
            e.prevent_default();
        }
    });
    // The mouse and the browser move the focus too.
    let _ = window_event_listener(ev::focusin, move |e| {
        let el = e.target().and_then(|t| t.dyn_into::<Element>().ok());
        if let Some(el) = &el {
            dom::note_stop(el);
        }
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

/// A key as the registry names it. Shift shows in the letters; Space has to be told.
fn name(e: &ev::KeyboardEvent) -> String {
    match e.key() {
        key if key == " " && e.shift_key() => keys::SHIFT_SPACE.into(),
        key => key,
    }
}

/// `held` keys repeat; only moving and scrolling do.
fn press(app: App, key: &str, held: bool) -> bool {
    if app.going.get_untracked() {
        if key == "Shift" || held {
            return held;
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
    if held && !k.act.repeats() {
        return true;
    }
    let pane = app.pane.get_untracked();
    match k.act {
        Act::Down if pane != Pane::List => dom::step_in(pane, 1),
        Act::Up if pane != Pane::List => dom::step_in(pane, -1),
        Act::Open | Act::Move if pane != Pane::List && dom::on_stop() => {
            if app.ready() {
                dom::press_stop();
            }
        }
        Act::Move | Act::MoveSeen | Act::Choose if !app.applies_now(k.act) => app.run(k.act, key),
        Act::Move | Act::MoveSeen | Act::Choose if !app.ready() => {}
        _ => app.run(k.act, key),
    }
    true
}

/// Whether the prompt took the key; the rest is typing.
fn prompt(app: App, m: &Mode, e: &ev::KeyboardEvent) -> bool {
    let typed = m.typed();
    let step = |by: isize| {
        app.step_choice(by);
        true
    };
    let key = e.key();
    match key.as_str() {
        "Enter" if e.shift_key() && m.lines() => return false,
        "Escape" | "Enter" if e.repeat() => return true,
        "Escape" => {
            app.step_out();
            return true;
        }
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
            if !e.repeat() && app.ready_to_choose() {
                app.choose(c.pick);
            }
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
