use brd_model::{HistoryEntry, Item, ItemPatch, Link, LinkPatch, Move, NewLink, ParsedLink};
use gloo_timers::future::TimeoutFuture;
use leptos::either::Either;
use leptos::html::{Input, Textarea};
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::hooks::{use_navigate, use_params_map};

use super::board::BoardCtx;
use crate::api::{self, Query};
use crate::components::history::History;
use crate::components::link_chip::{KindBadge, kind_title};
use crate::format::{full_time, rel_time, render_markdown};
use crate::toast::{report_error, report_error_as};
use crate::util::{autosize, autosize_on_mount, focus_on_mount, on_escape};

#[derive(Clone, Copy)]
struct Panel {
    board: BoardCtx,
    item: Query<Item>,
    history: Query<Vec<HistoryEntry>>,
}

impl Panel {
    /// Patch the item. Text edits pass the rev their draft started from as `base_rev`, so a
    /// change made elsewhere while editing surfaces as 409 instead of being overwritten.
    /// On conflict the item is refetched before returning, so callers can re-base.
    async fn save(self, patch: ItemPatch) -> bool {
        let Some(id) = self.item.data.try_get_untracked().flatten().map(|i| i.id) else {
            return false;
        };
        match api::patch_item(id, &patch).await {
            Ok(it) => {
                // The panel may show another item by now; leave that one alone.
                let shown = self.item.data.try_get_untracked().flatten();
                if shown.is_some_and(|i| i.id == id) {
                    self.item.data.set(Some(it.clone()));
                }
                self.board.upsert(it);
                self.history.refetch();
                true
            }
            Err(e) => {
                report_error_as(
                    &e,
                    "Item changed elsewhere — your draft is kept, review and save again",
                );
                if e.conflict() {
                    self.board.query.refetch();
                    self.item.refetched().await;
                }
                false
            }
        }
    }

    fn save_now(self, patch: ItemPatch) {
        spawn_local(async move {
            self.save(patch).await;
        });
    }

    fn links_changed(self) {
        self.item.refetch();
        self.history.refetch();
        self.board.query.refetch();
    }
}

/// A text field of the item, and how to patch it.
#[derive(Clone, Copy)]
struct Field {
    panel: Panel,
    value: Memo<String>,
    rev: Memo<i64>,
    patch: fn(String) -> ItemPatch,
}

impl Field {
    async fn save(self, value: String, base_rev: i64) -> bool {
        let patch = ItemPatch {
            base_rev: Some(base_rev),
            ..(self.patch)(value)
        };
        self.panel.save(patch).await
    }
}

#[component]
pub fn ItemPanel() -> impl IntoView {
    let params = use_params_map();
    let nav = use_navigate();
    let board = expect_context::<BoardCtx>();
    let id = Memo::new(move |_| params.read().get("id").unwrap_or_default());
    let item = Query::new(move || api::item(id.get()));
    let history = Query::new(move || api::item_history(id.get()));
    let panel = Panel {
        board,
        item,
        history,
    };
    let close = move || {
        nav(
            &format!("/b/{}", board.slug.get_untracked()),
            Default::default(),
        )
    };
    on_escape(close.clone());
    let close = Callback::new({
        let close = StoredValue::new_local(close);
        move |()| close.with_value(|c| c())
    });
    // Drafts belong to one item, so another item gets a fresh body.
    let loaded_id = Memo::new(move |_| item.data.with(|d| d.as_ref().map(|i| i.id)));

    view! {
        <div class="scrim" on:click=move |_| close.run(()) />
        <aside class="panel side">
            {move || {
                item.load_error()
                    .map(|e| {
                        view! {
                            <div class="side-head">
                                <span class="muted">"#" {id.get()}</span>
                                <span class="spacer" />
                                <CloseButton close />
                            </div>
                            <p class="error">{e}</p>
                        }
                    })
            }}
            {move || {
                loaded_id.get()?;
                let item = item.data.get_untracked()?;
                Some(view! { <ItemBody panel initial=item close /> })
            }}
        </aside>
    }
}

#[component]
fn CloseButton(close: Callback<()>) -> impl IntoView {
    view! {
        <button class="icon" on:click=move |_| close.run(()) title="Close (Esc)">
            "✕"
        </button>
    }
}

#[component]
fn ItemBody(panel: Panel, initial: Item, close: Callback<()>) -> impl IntoView {
    let id = initial.id;
    let data = panel.item.data;
    let item = Memo::new(move |_| data.get().unwrap_or_else(|| initial.clone()));
    let deleted = Memo::new(move |_| item.read().deleted);
    let status = Memo::new(move |_| item.read().status.clone());
    let rev = Memo::new(move |_| item.read().rev);
    let field = move |get: fn(&Item) -> &String, patch| Field {
        panel,
        value: Memo::new(move |_| get(&item.read()).clone()),
        rev,
        patch,
    };
    let title = field(
        |i| &i.title,
        |v| ItemPatch {
            title: Some(v),
            ..Default::default()
        },
    );
    let note = field(
        |i| &i.note,
        |v| ItemPatch {
            note: Some(v),
            ..Default::default()
        },
    );
    let description = field(
        |i| &i.description,
        |v| ItemPatch {
            description: Some(v),
            ..Default::default()
        },
    );
    let set_deleted = move |deleted| {
        panel.save_now(ItemPatch {
            deleted: Some(deleted),
            ..Default::default()
        })
    };
    let set_status = move |status| {
        panel.save_now(ItemPatch {
            mv: Some(Move {
                status,
                before_id: None,
            }),
            ..Default::default()
        })
    };
    // Relative times read `data`, not the memo, so every refetch refreshes them.
    let since = move |at: fn(&Item) -> &String| {
        data.with(|d| d.as_ref().map(|i| rel_time(at(i))).unwrap_or_default())
    };
    let status_options = move || {
        let columns = panel.board.columns.get();
        let unknown = (!columns.iter().any(|c| c.key == *status.read())).then(|| {
            let key = status.get();
            view! {
                <option value=key.clone() prop:selected=true>
                    {key.clone()}
                    " (unknown)"
                </option>
            }
        });
        let known = columns
            .into_iter()
            .map(|c| {
                let label = format!("{}{}", c.name, if c.hidden { " (hidden)" } else { "" });
                view! {
                    <option value=c.key.clone() prop:selected=move || *status.read() == c.key>
                        {label}
                    </option>
                }
            })
            .collect_view();
        view! {
            {known}
            {unknown}
        }
    };

    view! {
        <div class="side-head">
            <span class="mono muted">{format!("#{id}")}</span>
            <span class="muted small" title=move || full_time(&item.read().updated_at)>
                {move || {
                    let when = since(|i| &i.updated_at);
                    format!("rev {} · {} · {when}", rev.get(), item.read().updated_by)
                }}
            </span>
            <span class="spacer" />
            <Show when=move || !deleted.get()>
                <button
                    class="ghost small danger"
                    title="Soft delete: hidden everywhere, kept in history, restorable"
                    on:click=move |_| set_deleted(true)
                >
                    "Delete"
                </button>
            </Show>
            <CloseButton close />
        </div>
        <Show when=move || deleted.get()>
            <div class="banner">
                "Deleted. "
                <button class="link-button" on:click=move |_| set_deleted(false)>
                    "Restore"
                </button>
            </div>
        </Show>

        <TitleField field=title />

        <div class="meta-row">
            <label class="muted small">"Status"</label>
            <select on:change:target=move |e| set_status(e.target().value())>{status_options}</select>
            <span class="muted small" title=move || full_time(&item.read().created_at)>
                "created "
                {move || since(|i| &i.created_at)}
            </span>
        </div>

        <TextBlock
            label="Status note"
            class="section note-block"
            field=note
            placeholder="Where does this stand? Blockers, next step, who's waiting on whom…"
        />
        <TextBlock
            label="Description"
            class="section"
            field=description
            placeholder="Add a description (markdown)"
        />

        <Links panel item />

        <section class="section">
            <h4>"History"</h4>
            <History
                entries=panel.history.data
                columns=panel.board.columns
                board_slug=panel.board.slug
            />
        </section>
    }
}

#[component]
fn TitleField(field: Field) -> impl IntoView {
    let Field { value, rev, .. } = field;
    let draft = RwSignal::new(value.get_untracked());
    let dirty = RwSignal::new(false);
    let base = StoredValue::new(rev.get_untracked()); // rev the draft started from
    let input = NodeRef::<Textarea>::new();
    autosize_on_mount(input);
    // Follow upstream changes unless there is an unsaved draft.
    Effect::new(move || {
        let v = value.get();
        if !dirty.get_untracked() {
            draft.set(v);
        }
    });
    let reset = move || {
        dirty.set(false);
        draft.set(value.get_untracked());
    };
    let commit = move |_| {
        // The field also blurs while the panel is being removed.
        let Some(v) = draft.try_get_untracked() else {
            return;
        };
        let v = v.trim().to_string();
        if v.is_empty() || v == *value.read_untracked() {
            return reset();
        }
        spawn_local(async move {
            let saved = field.save(v.clone(), base.get_value()).await;
            // The panel may have closed meanwhile.
            let (Some(now), Some(latest)) = (draft.try_get_untracked(), rev.try_get_untracked())
            else {
                return;
            };
            if saved {
                // Keep dirty if the user typed more while the save was in flight.
                return dirty.set(now.trim() != v);
            }
            // Conflict: the item was refetched; saving again overwrites knowingly.
            base.set_value(latest);
            if let Some(el) = input.get_untracked() {
                let _ = el.focus();
            }
        });
    };
    view! {
        <textarea
            class="title-input"
            rows="1"
            prop:value=draft
            node_ref=input
            on:focus=move |_| {
                if !dirty.get_untracked() {
                    base.set_value(rev.get_untracked());
                }
            }
            on:blur=commit
            on:input:target=move |e| {
                dirty.set(true);
                draft.set(e.target().value().replace('\n', " "));
                autosize(&e.target());
            }
            on:keydown:target=move |e| match e.key().as_str() {
                "Enter" => {
                    e.prevent_default();
                    let _ = e.target().blur();
                }
                "Escape" => {
                    reset();
                    let _ = e.target().blur();
                }
                _ => {}
            }
        />
    }
}

/// Markdown field with view mode and edit mode (write/preview). Draft survives a failed save.
#[component]
fn TextBlock(
    label: &'static str,
    class: &'static str,
    placeholder: &'static str,
    field: Field,
) -> impl IntoView {
    let Field { value, rev, .. } = field;
    let editing = RwSignal::new(false);
    let preview = RwSignal::new(false);
    let draft = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let base = StoredValue::new(0); // rev the draft started from
    let start = move || {
        base.set_value(rev.get_untracked());
        draft.set(value.get_untracked());
        preview.set(false);
        editing.set(true);
    };
    let commit = move || {
        let v = draft.get_untracked();
        if v == *value.read_untracked() {
            return editing.set(false);
        }
        busy.set(true);
        spawn_local(async move {
            let saved = field.save(v, base.get_value()).await;
            busy.set(false);
            if saved {
                editing.set(false);
            } else if let Some(latest) = rev.try_get_untracked() {
                // Conflict: the item was refetched; saving again overwrites knowingly.
                base.set_value(latest);
            }
        });
    };
    let head = move || {
        if editing.get() {
            Either::Left(view! {
                <div class="seg">
                    <button class:on=move || !preview.get() on:click=move |_| preview.set(false)>
                        "Write"
                    </button>
                    <button class:on=preview on:click=move |_| preview.set(true)>
                        "Preview"
                    </button>
                </div>
            })
        } else {
            Either::Right(view! {
                <button class="ghost small" on:click=move |_| start()>
                    "Edit"
                </button>
            })
        }
    };
    let read_view = move || {
        let v = value.get();
        if v.trim().is_empty() {
            Either::Left(view! {
                <div class="placeholder" on:click=move |_| start()>
                    {placeholder}
                </div>
            })
        } else {
            Either::Right(view! {
                <div class="md" inner_html=render_markdown(&v) on:dblclick=move |_| start() />
            })
        }
    };
    let preview_html = move || {
        let d = draft.read();
        render_markdown(if d.is_empty() {
            "_Nothing to preview_"
        } else {
            &d
        })
    };
    let on_key = move |e: leptos::ev::KeyboardEvent| match e.key().as_str() {
        "Enter" if e.meta_key() || e.ctrl_key() => commit(),
        "Escape" => editing.set(false),
        _ => {}
    };
    view! {
        <section class=class>
            <div class="section-head">
                <h4>{label}</h4>
                <span class="spacer" />
                {head}
            </div>
            <Show when=move || editing.get() fallback=move || read_view>
                <Show
                    when=move || !preview.get()
                    fallback=move || view! { <div class="md preview" inner_html=preview_html /> }
                >
                    {
                        let input = NodeRef::<Textarea>::new();
                        focus_on_mount(input);
                        autosize_on_mount(input);
                        view! {
                            <textarea
                                class="md-input"
                                prop:value=draft
                                placeholder=placeholder
                                node_ref=input
                                on:input:target=move |e| {
                                    draft.set(e.target().value());
                                    autosize(&e.target());
                                }
                                on:keydown=on_key
                            />
                        }
                    }
                </Show>
                <div class="actions">
                    <span class="muted small">"⌘↵ to save · Esc to cancel"</span>
                    <span class="spacer" />
                    <button class="ghost small" on:click=move |_| editing.set(false)>
                        "Cancel"
                    </button>
                    <button class="primary small" disabled=busy on:click=move |_| commit()>
                        "Save"
                    </button>
                </div>
            </Show>
        </section>
    }
}

#[component]
fn Links(panel: Panel, item: Memo<Item>) -> impl IntoView {
    let url = RwSignal::new(String::new());
    let label = RwSignal::new(String::new());
    let parsed = RwSignal::new(None::<Result<ParsedLink, String>>);
    let busy = RwSignal::new(false);
    let seq = StoredValue::new(0u32);
    let links = Memo::new(move |_| item.read().links.clone());

    let on_url = move |v: String| {
        seq.update_value(|n| *n += 1);
        let mine = seq.get_value();
        parsed.set(None);
        url.set(v.clone());
        if v.trim().is_empty() {
            return;
        }
        spawn_local(async move {
            TimeoutFuture::new(250).await;
            if seq.try_get_value() != Some(mine) {
                return;
            }
            let result = api::parse_link(v.trim()).await.map_err(|e| e.to_string());
            if seq.try_get_value() == Some(mine) {
                parsed.set(Some(result));
            }
        });
    };
    let add = move || {
        let label_text = label.get_untracked().trim().to_string();
        let new = NewLink {
            url: url.get_untracked().trim().to_string(),
            label: (!label_text.is_empty()).then_some(label_text),
        };
        if new.url.is_empty() || busy.get_untracked() {
            return;
        }
        busy.set(true);
        let id = item.read_untracked().id;
        spawn_local(async move {
            match api::add_link(id, &new).await {
                Ok(_) => {
                    url.set(String::new());
                    label.set(String::new());
                    parsed.set(None);
                    panel.links_changed();
                }
                Err(e) => report_error(&e),
            }
            busy.set(false);
        });
    };
    let on_enter = move |e: leptos::ev::KeyboardEvent| {
        if e.key() == "Enter" {
            add();
        }
    };
    let preview = move || match parsed.get() {
        Some(Ok(p)) => {
            let text = format!("{} · {}", kind_title(&p.kind), p.text());
            Either::Left(view! {
                <KindBadge kind=p.kind />
                <span class="small">{text}</span>
            })
        }
        other => {
            let text = other.and_then(Result::err).unwrap_or("parsing…".into());
            Either::Right(view! { <span class="muted small">{text}</span> })
        }
    };
    let has_url = Memo::new(move |_| !url.read().trim().is_empty());
    view! {
        <section class="section">
            <div class="section-head">
                <h4>"Links"</h4>
                <span class="muted small">
                    {move || Some(links.read().len()).filter(|n| *n > 0)}
                </span>
            </div>
            <ul class="links">
                <For each=move || links.get() key=|l| l.id let:l>
                    <LinkRow panel links initial=l />
                </For>
            </ul>
            <div class="link-add">
                <input
                    placeholder="Paste a Slack, Jira, GitHub PR, Sentry or any URL"
                    prop:value=url
                    on:input:target=move |e| on_url(e.target().value())
                    on:keydown=on_enter
                />
                <Show when=move || has_url.get()>
                    <div class="link-preview">
                        {preview}
                        <span class="spacer" />
                        <input
                            class="small-input"
                            placeholder="label (optional)"
                            prop:value=label
                            on:input:target=move |e| label.set(e.target().value())
                            on:keydown=on_enter
                        />
                        <button
                            class="primary small"
                            disabled=move || {
                                busy.get() || parsed.with(|p| matches!(p, Some(Err(_))))
                            }
                            on:click=move |_| add()
                        >
                            "Add"
                        </button>
                    </div>
                </Show>
            </div>
        </section>
    }
}

#[component]
fn LinkRow(panel: Panel, links: Memo<Vec<Link>>, initial: Link) -> impl IntoView {
    let id = initial.id;
    let kind = initial.kind.clone();
    let title = kind_title(&kind);
    let link = Memo::new(move |prev: Option<&Link>| {
        let found = links.read().iter().find(|l| l.id == id).cloned();
        found
            .or_else(|| prev.cloned())
            .unwrap_or_else(|| initial.clone())
    });
    let label = move || link.read_untracked().label.clone().unwrap_or_default();
    let editing = RwSignal::new(false);
    let draft = RwSignal::new(String::new());
    let base = StoredValue::new(0); // rev the label draft started from
    let edit = move |_| {
        base.set_value(link.read_untracked().rev);
        draft.set(label());
        editing.set(true);
    };
    let save_label = move |_| {
        // Also runs when the input blurs because it is being removed, after Escape or when
        // the panel closes.
        if editing.try_get_untracked() != Some(true) {
            return;
        }
        editing.set(false);
        if draft.get_untracked() == label() {
            return;
        }
        let patch = LinkPatch {
            base_rev: Some(base.get_value()),
            label: Some(draft.get_untracked()),
        };
        spawn_local(async move {
            if let Err(e) = api::patch_link(id, &patch).await {
                report_error(&e);
            }
            panel.links_changed();
        });
    };
    let remove = move |_| {
        spawn_local(async move {
            match api::remove_link(id).await {
                Ok(_) => panel.links_changed(),
                Err(e) => report_error(&e),
            }
        });
    };
    let anchor = move || {
        view! {
            <a
                href=move || link.read().url.clone()
                target="_blank"
                rel="noopener noreferrer"
                title=move || link.read().url.clone()
            >
                {move || link.read().text()}
            </a>
        }
    };
    view! {
        <li class="link-row">
            <KindBadge kind />
            <Show when=move || editing.get() fallback=anchor>
                {
                    let input = NodeRef::<Input>::new();
                    focus_on_mount(input);
                    view! {
                        <input
                            class="small-input grow"
                            node_ref=input
                            prop:value=draft
                            placeholder=move || link.read().derived_text()
                            on:input:target=move |e| draft.set(e.target().value())
                            on:blur=save_label
                            on:keydown:target=move |e| match e.key().as_str() {
                                "Enter" => {
                                    let _ = e.target().blur();
                                }
                                "Escape" => editing.set(false),
                                _ => {}
                            }
                        />
                    }
                }
            </Show>
            <span class="muted small kind-name">{title}</span>
            <span class="spacer" />
            <button class="icon" title="Edit label" on:click=edit>
                "✎"
            </button>
            <button class="icon danger" title="Remove link" on:click=remove>
                "✕"
            </button>
        </li>
    }
}
