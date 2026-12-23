use std::collections::HashMap;

use brd_model::{Board, BoardPatch};
use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::hooks::use_navigate;

use super::board::BoardCtx;
use crate::api::{self, Query};
use crate::components::column_editor::{ColumnEditor, validate_columns};
use crate::components::history::History;
use crate::format::slugify;
use crate::toast::{info, report_error, report_error_as};
use crate::util::on_escape;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Settings,
    Activity,
    History,
}

#[component]
pub fn BoardSettings() -> impl IntoView {
    let nav = use_navigate();
    let ctx = expect_context::<BoardCtx>();
    let tab = RwSignal::new(Tab::Settings);
    let close = move || {
        nav(
            &format!("/b/{}", ctx.slug.get_untracked()),
            Default::default(),
        )
    };
    on_escape(close.clone());
    let tab_button = move |t: Tab, label: &'static str| {
        view! {
            <button class:on=move || tab.get() == t on:click=move |_| tab.set(t)>
                {label}
            </button>
        }
    };
    view! {
        <div class="scrim" on:click={
            let close = close.clone();
            move |_| close()
        } />
        <aside class="panel side">
            <div class="side-head">
                <div class="seg">
                    {tab_button(Tab::Settings, "Settings")}
                    {tab_button(Tab::Activity, "Activity")}
                    {tab_button(Tab::History, "Board history")}
                </div>
                <span class="spacer" />
                <button class="icon" on:click=move |_| close() title="Close (Esc)">
                    "✕"
                </button>
            </div>
            <Show when=move || tab.get() == Tab::Settings && ctx.board.read().is_some()>
                {ctx.board.get_untracked().map(|base| view! { <SettingsForm base /> })}
            </Show>
            <Show when=move || tab.get() == Tab::Activity>
                <Activity />
            </Show>
            <Show when=move || tab.get() == Tab::History>
                <BoardHistory />
            </Show>
        </aside>
    }
}

#[component]
fn Activity() -> impl IntoView {
    let ctx = expect_context::<BoardCtx>();
    let entries = Query::new(move || api::board_activity(ctx.slug.get())).data;
    view! { <History entries columns=ctx.columns board_slug=ctx.slug empty="No activity yet" /> }
}

#[component]
fn BoardHistory() -> impl IntoView {
    let ctx = expect_context::<BoardCtx>();
    let entries = Query::new(move || api::board_history(ctx.slug.get())).data;
    view! { <History entries columns=ctx.columns board_slug=ctx.slug /> }
}

/// `base` is the board as it was when the form opened; its rev guards against concurrent edits.
#[component]
fn SettingsForm(base: Board) -> impl IntoView {
    let nav = use_navigate();
    let ctx = expect_context::<BoardCtx>();
    let name = RwSignal::new(base.name.clone());
    let slug = RwSignal::new(base.slug.clone());
    let columns = RwSignal::new(base.columns.clone());
    let err = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let locked_keys = base.columns.iter().map(|c| c.key.clone()).collect();
    let base_slug = base.slug.clone();
    let base = StoredValue::new(base);
    let counts = Memo::new(move |_| {
        let mut counts = HashMap::<String, usize>::new();
        ctx.query.data.with(|d| {
            for it in d.iter().flat_map(|d| &d.items).filter(|it| !it.deleted) {
                *counts.entry(it.status.clone()).or_default() += 1;
            }
        });
        counts
    });
    let archived = Memo::new(move |_| ctx.board.get().is_some_and(|b| b.archived));
    let stale = move || {
        ctx.board
            .get()
            .is_some_and(|b| b.rev != base.with_value(|base| base.rev))
    };

    let validate = move || {
        if name.read_untracked().trim().is_empty() {
            return Err("Name is required".to_string());
        }
        if slug.read_untracked().is_empty() {
            return Err("Slug is required".into());
        }
        let columns = columns.read_untracked();
        validate_columns(&columns)?;
        let counts = counts.read_untracked();
        let in_use: Vec<String> = base.with_value(|base| {
            base.columns
                .iter()
                .filter(|c| counts.contains_key(&c.key) && !columns.iter().any(|n| n.key == c.key))
                .map(|c| format!("\"{}\"", c.name))
                .collect()
        });
        if in_use.is_empty() {
            Ok(())
        } else {
            let names = in_use.join(", ");
            Err(format!("Move items out of {names} before removing"))
        }
    };
    let submit_nav = nav.clone();
    let submit = move |e: ev::SubmitEvent| {
        e.prevent_default();
        if let Err(e) = validate() {
            return err.set(Some(e));
        }
        err.set(None);
        busy.set(true);
        let base = base.get_value();
        let patch = BoardPatch {
            base_rev: Some(base.rev),
            name: Some(name.get_untracked().trim().to_string()),
            slug: Some(slug.get_untracked()),
            columns: Some(columns.get_untracked()),
            ..Default::default()
        };
        let nav = submit_nav.clone();
        spawn_local(async move {
            let saved = api::patch_board(&base.slug, &patch).await;
            busy.set(false);
            match saved {
                Ok(b) => {
                    info("Board saved");
                    ctx.query.refetch();
                    nav(&format!("/b/{}", b.slug), Default::default());
                }
                Err(e) => {
                    report_error_as(
                        &e,
                        "Board changed elsewhere — reopen settings to edit the latest",
                    );
                    err.set(Some(e.to_string()));
                    if e.conflict() {
                        ctx.query.refetch();
                    }
                }
            }
        });
    };
    let toggle_archive = move |_| {
        let was_archived = archived.get_untracked();
        let patch = BoardPatch {
            base_rev: ctx.board.get_untracked().map(|b| b.rev),
            archived: Some(!was_archived),
            ..Default::default()
        };
        let slug = base.with_value(|b| b.slug.clone());
        let nav = nav.clone();
        spawn_local(async move {
            match api::patch_board(&slug, &patch).await {
                Ok(_) if was_archived => ctx.query.refetch(),
                Ok(_) => nav("/", Default::default()),
                Err(e) => report_error(&e),
            }
        });
    };

    view! {
        <form class="settings" on:submit=submit>
            <Show when=stale>
                <div class="banner">
                    "This board changed since you opened settings. Saving will be rejected — reopen to edit the latest."
                </div>
            </Show>
            <div class="field-row">
                <label>
                    "Name"
                    <input
                        prop:value=name
                        on:input:target=move |e| name.set(e.target().value())
                    />
                </label>
                <label>
                    "Slug"
                    <input
                        class="mono"
                        prop:value=slug
                        on:input:target=move |e| slug.set(slugify(&e.target().value()))
                    />
                </label>
            </div>
            <h3>"Columns"</h3>
            <ColumnEditor columns locked_keys counts />
            {move || err.get().map(|e| view! { <p class="error">{e}</p> })}
            <div class="actions">
                <button type="button" class="ghost danger" on:click=toggle_archive>
                    {move || if archived.get() { "Unarchive board" } else { "Archive board" }}
                </button>
                <span class="spacer" />
                <button class="primary" disabled=busy>
                    "Save"
                </button>
            </div>
            <p class="muted small">
                "CLI: " <code>{format!("cd your-project && echo {base_slug} > .brd")}</code>
                " makes " <code>"brd"</code> " commands default to this board."
            </p>
        </form>
    }
}
