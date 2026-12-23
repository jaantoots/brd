use std::sync::LazyLock;
use std::time::Duration;

use leptos::prelude::*;

use crate::api::ApiError;

#[derive(Clone)]
struct Toast {
    id: u64,
    text: String,
    kind: &'static str,
}

static TOASTS: LazyLock<ArcRwSignal<Vec<Toast>>> = LazyLock::new(|| ArcRwSignal::new(vec![]));
static NEXT_ID: LazyLock<ArcStoredValue<u64>> = LazyLock::new(|| ArcStoredValue::new(0));

fn dismiss(id: u64) {
    TOASTS.update(|t| t.retain(|x| x.id != id));
}

fn push(text: String, kind: &'static str, millis: u64) {
    NEXT_ID.update_value(|n| *n += 1);
    let id = NEXT_ID.get_value();
    TOASTS.update(|t| t.push(Toast { id, text, kind }));
    set_timeout(move || dismiss(id), Duration::from_millis(millis));
}

pub fn info(text: &str) {
    push(text.into(), "info", 3000);
}

/// Report a failed mutation. Conflicts get a softer message since callers refetch.
pub fn report_error(e: &ApiError) {
    report_error_as(e, "Changed elsewhere — reloaded latest");
}

pub fn report_error_as(e: &ApiError, conflict_text: &str) {
    let text = if e.conflict() {
        format!("{conflict_text}: {e}")
    } else {
        e.to_string()
    };
    push(text, "error", 6000);
}

#[component]
pub fn Toasts() -> impl IntoView {
    view! {
        <div class="toasts">
            <For each=move || TOASTS.get() key=|t| t.id let:t>
                <div class=format!("toast {}", t.kind) on:click=move |_| dismiss(t.id)>
                    {t.text}
                </div>
            </For>
        </div>
    }
}
