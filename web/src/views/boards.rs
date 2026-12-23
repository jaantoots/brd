use brd_model::{Board, NewBoard, default_columns};
use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::components::A;
use leptos_router::hooks::use_navigate;

use crate::api::{self, Query};
use crate::components::column_editor::{ColumnEditor, validate_columns};
use crate::format::{rel_time, slugify};
use crate::toast::report_error;
use crate::util::focus_on_mount;

#[component]
pub fn Boards() -> impl IntoView {
    let show_archived = RwSignal::new(false);
    let creating = RwSignal::new(false);
    let boards = Query::new(move || api::boards(show_archived.get()));
    let cards = move || {
        boards
            .data
            .get()
            .map(|bs| bs.into_iter().map(board_card).collect_view())
    };
    let is_empty = Memo::new(move |_| boards.data.with(|b| b.as_ref().is_some_and(Vec::is_empty)));
    view! {
        <div class="page">
            <header class="topbar">
                <span class="brand">"brd"</span>
                <span class="crumb">"Boards"</span>
                <span class="spacer" />
                <label class="toggle">
                    <input
                        type="checkbox"
                        prop:checked=show_archived
                        on:change:target=move |e| show_archived.set(e.target().checked())
                    />
                    "archived"
                </label>
                <button class="primary small" on:click=move |_| creating.set(true)>
                    "New board"
                </button>
            </header>
            <main class="boards">
                <Show when=move || creating.get()>
                    <NewBoardForm on_cancel=move || creating.set(false) />
                </Show>
                {move || boards.error.get().map(|e| view! { <p class="error">{e.to_string()}</p> })}
                <Show when=move || is_empty.get() && !creating.get()>
                    <div class="empty">
                        <p>"No boards yet."</p>
                        <button class="primary" on:click=move |_| creating.set(true)>
                            "Create your first board"
                        </button>
                        <p class="muted">
                            "or from the CLI: " <code>"brd board new myproject"</code>
                        </p>
                    </div>
                </Show>
                <div class="board-grid">{cards}</div>
            </main>
        </div>
    }
}

fn board_card(b: Board) -> impl IntoView {
    let columns = b
        .columns
        .into_iter()
        .map(|c| {
            view! {
                <span class="bc-col" style=("--col", c.color)>
                    {c.name}
                </span>
            }
        })
        .collect_view();
    let class = if b.archived {
        "board-card archived"
    } else {
        "board-card"
    };
    view! {
        <A href=format!("/b/{}", b.slug) attr:class=class>
            <div class="bc-name">{b.name}</div>
            <div class="bc-slug mono">{b.slug.clone()}</div>
            <div class="bc-cols">{columns}</div>
            <div class="muted small">"updated " {rel_time(&b.updated_at)}</div>
        </A>
    }
}

#[component]
fn NewBoardForm(on_cancel: impl Fn() + 'static) -> impl IntoView {
    let nav = use_navigate();
    let name = RwSignal::new(String::new());
    let slug = RwSignal::new(String::new());
    let slug_touched = RwSignal::new(false);
    let columns = RwSignal::new(default_columns());
    let busy = RwSignal::new(false);
    let err = RwSignal::new(None::<String>);
    let name_input = NodeRef::new();
    focus_on_mount::<leptos::html::Input>(name_input);

    let submit = move |e: ev::SubmitEvent| {
        e.prevent_default();
        let title = name.get_untracked().trim().to_string();
        let mut s = slug.get_untracked();
        if s.is_empty() {
            s = slugify(&title);
        }
        let invalid = if title.is_empty() {
            Err("Name is required".into())
        } else if s.is_empty() {
            Err("Slug is required".into())
        } else {
            validate_columns(&columns.read_untracked())
        };
        if let Err(e) = invalid {
            return err.set(Some(e));
        }
        let new = NewBoard {
            slug: s,
            name: Some(title),
            columns: Some(columns.get_untracked()),
        };
        busy.set(true);
        let nav = nav.clone();
        spawn_local(async move {
            let created = api::create_board(&new).await;
            busy.set(false);
            match created {
                Ok(b) => nav(&format!("/b/{}", b.slug), Default::default()),
                Err(e) => {
                    report_error(&e);
                    err.set(Some(e.to_string()));
                }
            }
        });
    };

    view! {
        <form class="panel new-board" on:submit=submit>
            <h2>"New board"</h2>
            <div class="field-row">
                <label>
                    "Name"
                    <input
                        node_ref=name_input
                        prop:value=name
                        on:input:target=move |e| {
                            name.set(e.target().value());
                            if !slug_touched.get_untracked() {
                                slug.set(slugify(&e.target().value()));
                            }
                        }
                        placeholder="Payments migration"
                    />
                </label>
                <label>
                    "Slug"
                    <input
                        class="mono"
                        prop:value=slug
                        on:input:target=move |e| {
                            slug_touched.set(true);
                            slug.set(slugify(&e.target().value()));
                        }
                        placeholder="payments-migration"
                    />
                </label>
            </div>
            <h3>"Columns"</h3>
            <ColumnEditor columns />
            {move || err.get().map(|e| view! { <p class="error">{e}</p> })}
            <div class="actions">
                <button type="button" class="ghost" on:click=move |_| on_cancel()>
                    "Cancel"
                </button>
                <button class="primary" disabled=busy>
                    "Create board"
                </button>
            </div>
        </form>
    }
}
