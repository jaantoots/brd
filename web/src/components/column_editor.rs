use std::collections::{HashMap, HashSet};

use brd_model::Column;
use leptos::ev;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::Node;

use crate::format::slugify;

/// Mid-tone hues that read on both light and dark backgrounds.
const PALETTE: [(&str, &str); 10] = [
    ("Gray", "#8b8d98"),
    ("Red", "#e5484d"),
    ("Orange", "#f76b15"),
    ("Amber", "#f5a524"),
    ("Green", "#30a46c"),
    ("Teal", "#12a594"),
    ("Blue", "#0090ff"),
    ("Indigo", "#3e63dd"),
    ("Purple", "#8e4ec6"),
    ("Pink", "#d6409f"),
];

/// Edits a column list. Keys of columns that already exist on the board (`locked_keys`)
/// are read-only because items reference them; new columns derive a key from the name
/// until the key is edited by hand.
#[component]
pub fn ColumnEditor(
    columns: RwSignal<Vec<Column>>,
    #[prop(optional)] locked_keys: HashSet<String>,
    #[prop(optional, into)] counts: Signal<HashMap<String, usize>>,
) -> impl IntoView {
    let locked_keys = StoredValue::new(locked_keys);
    let len = Memo::new(move |_| columns.read().len());
    let add = move |_| {
        columns.update(|cols| {
            let n = (cols.len() + 1..)
                .find(|n| !cols.iter().any(|c| c.key == format!("col{n}")))
                .expect("unbounded range");
            cols.push(Column {
                key: format!("col{n}"),
                name: format!("Column {n}"),
                ..Default::default()
            });
        });
    };
    view! {
        <div class="col-editor">
            <div class="col-row head">
                <span />
                <span>"Name"</span>
                <span>"Key"</span>
                <span>"Color"</span>
                <span title="Work-in-progress limit: the most items this column should hold; its count turns red when exceeded">
                    "WIP limit"
                </span>
                <span title="Hidden columns are left out of the board view (and brd ls) by default — for lifecycle states like Archived or Won't do">
                    "Hidden"
                </span>
                <span />
            </div>
            // Rows are keyed by position, so editing a field doesn't recreate the row and
            // steal focus.
            <For each=move || 0..len.get() key=|i| *i let:i>
                <ColumnRow columns i locked_keys counts />
            </For>
            <button type="button" class="ghost small" on:click=add>
                "+ Add column"
            </button>
        </div>
    }
}

#[component]
fn ColumnRow(
    columns: RwSignal<Vec<Column>>,
    i: usize,
    locked_keys: StoredValue<HashSet<String>>,
    counts: Signal<HashMap<String, usize>>,
) -> impl IntoView {
    // The default only shows for a moment while a removed last row goes away.
    let col = Memo::new(move |_| columns.read().get(i).cloned().unwrap_or_default());
    let update = move |f: &dyn Fn(&mut Column)| columns.update(|cols| f(&mut cols[i]));
    let is_locked = move |key: &str| locked_keys.with_value(|k| k.contains(key));
    let locked = move || is_locked(&col.read().key);
    let set_name = move |name: String| {
        update(&|c| {
            let placeholder = c
                .key
                .strip_prefix("col")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            let auto_key = !is_locked(&c.key) && (c.key == slugify(&c.name) || placeholder);
            let slug = slugify(&name);
            if auto_key && !slug.is_empty() {
                c.key = slug;
            }
            c.name = name.clone();
        });
    };
    let set_color = move |color: Option<String>| update(&|c| c.color = color.clone());
    let key_title = move || {
        if locked() {
            "Existing column keys are fixed (items reference them)"
        } else {
            "Stable key used by items and the CLI"
        }
    };
    let remove_title = move || match counts.read().get(&col.read().key) {
        Some(n) => format!("{n} item(s) here — move them before removing"),
        None => "Remove column".into(),
    };
    view! {
        <div class="col-row">
            <span class="col-move">
                <button
                    type="button"
                    class="icon"
                    disabled=i == 0
                    on:click=move |_| columns.update(|c| c.swap(i, i - 1))
                    title="Move up"
                >
                    "↑"
                </button>
                <button
                    type="button"
                    class="icon"
                    disabled=move || { i + 1 >= columns.read().len() }
                    on:click=move |_| columns.update(|c| c.swap(i, i + 1))
                    title="Move down"
                >
                    "↓"
                </button>
            </span>
            <input
                prop:value=move || col.get().name
                placeholder="Name"
                on:input:target=move |e| set_name(e.target().value())
            />
            <input
                class="mono"
                prop:value=move || col.get().key
                disabled=locked
                title=key_title
                on:input:target=move |e| {
                    let key = slugify(&e.target().value());
                    update(&|c| c.key = key.clone());
                }
            />
            <ColorPicker
                value=Signal::derive(move || col.get().color)
                on_pick=set_color
            />
            <input
                type="number"
                min="0"
                placeholder="—"
                prop:value=move || col.get().wip_limit.map(|n| n.to_string()).unwrap_or_default()
                on:input:target=move |e| {
                    let limit = e.target().value().parse().ok().filter(|n| *n > 0);
                    update(&|c| c.wip_limit = limit);
                }
            />
            <input
                type="checkbox"
                class="col-hidden"
                prop:checked=move || col.get().hidden
                title="Leave this column out of the board view by default"
                on:change:target=move |e| {
                    let hidden = e.target().checked();
                    update(&|c| c.hidden = hidden);
                }
            />
            <button
                type="button"
                class="icon danger"
                disabled=move || columns.read().len() <= 1
                title=remove_title
                on:click=move |_| {
                    columns
                        .update(|c| {
                            c.remove(i);
                        })
                }
            >
                "✕"
            </button>
        </div>
    }
}

pub fn validate_columns(cols: &[Column]) -> Result<(), String> {
    if cols.is_empty() {
        return Err("At least one column is required".into());
    }
    let mut seen = HashSet::new();
    for c in cols {
        if c.key.is_empty() {
            return Err("Every column needs a key".into());
        }
        if c.name.trim().is_empty() {
            return Err(format!("Column \"{}\" needs a name", c.key));
        }
        if !seen.insert(&c.key) {
            return Err(format!("Duplicate column key \"{}\"", c.key));
        }
    }
    Ok(())
}

#[component]
fn ColorPicker(
    value: Signal<Option<String>>,
    #[prop(into)] on_pick: Callback<Option<String>>,
) -> impl IntoView {
    let open = RwSignal::new(false);
    let pick = move |c: Option<&str>| {
        on_pick.run(c.map(str::to_string));
        open.set(false);
    };
    let title = move || match value.get() {
        None => "No color".to_string(),
        Some(v) => PALETTE
            .iter()
            .find(|(_, hex)| *hex == v)
            .map_or(v, |(name, _)| name.to_string()),
    };
    let on_focusout = move |e: ev::FocusEvent| {
        let picker = e.current_target().map(|t| t.unchecked_into::<Node>());
        let next = e.related_target().and_then(|t| t.dyn_into::<Node>().ok());
        if !picker.is_some_and(|p| next.is_some() && p.contains(next.as_ref())) {
            open.set(false);
        }
    };
    let swatches = move || {
        PALETTE
            .into_iter()
            .map(|(name, hex)| {
                view! {
                    <button
                        type="button"
                        class="swatch"
                        class:selected=move || value.get().as_deref() == Some(hex)
                        style:background=hex
                        title=name
                        on:click=move |_| pick(Some(hex))
                    />
                }
            })
            .collect_view()
    };
    view! {
        <span
            class="color-picker"
            on:focusout=on_focusout
            on:keydown=move |e| {
                if e.key() == "Escape" {
                    open.set(false);
                }
            }
        >
            <button
                type="button"
                class="swatch"
                class:none=move || value.get().is_none()
                style:background=move || value.get()
                title=title
                on:click=move |_| open.update(|o| *o = !*o)
            />
            <Show when=move || open.get()>
                <span class="palette">
                    {swatches}
                    <button
                        type="button"
                        class="swatch none"
                        class:selected=move || value.get().is_none()
                        title="No color"
                        on:click=move |_| pick(None)
                    />
                </span>
            </Show>
        </span>
    }
}
