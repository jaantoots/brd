use std::cmp::Ordering;
use std::collections::HashSet;

use brd_model::{Board, BoardWithItems, Column, Item, ItemPatch, Move, NewItem};
use leptos::ev;
use leptos::html::{Div, Input, Main};
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::components::{A, Outlet};
use leptos_router::hooks::{use_navigate, use_params_map};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::Closure;
use web_sys::{Element, ResizeObserver, ResizeObserverEntry};

use crate::api::{self, Query};
use crate::components::link_chip::LinkChip;
use crate::lane_layout::{CardBox, drop_before, lane_layout, lane_width};
use crate::toast::report_error;
use crate::util::{focus_on_mount, on_window_key, within};

/// The open board, shared with the panels shown over it.
#[derive(Clone, Copy)]
pub struct BoardCtx {
    pub slug: Memo<String>,
    pub query: Query<BoardWithItems>,
    pub board: Memo<Option<Board>>,
    pub columns: Memo<Vec<Column>>,
    /// Column whose quick-add input is open.
    adding_in: RwSignal<Option<String>>,
    /// The one quick-add draft: it survives closing the input and follows it between lanes.
    new_title: RwSignal<String>,
    adding: RwSignal<bool>,
}

impl BoardCtx {
    /// Put an item the server returned (or an optimistic change) on the board.
    pub fn upsert(self, it: Item) {
        self.query.data.update(|d| {
            let Some(d) = d else { return };
            match d.items.iter_mut().find(|x| x.id == it.id) {
                Some(x) => *x = it,
                None => d.items.push(it),
            }
        });
    }
}

/// Key of the lane for items whose column is gone; real columns always have a key.
const ORPHAN: &str = "";

#[derive(Clone, Default, PartialEq)]
struct Lane {
    col: Column,
    /// Items passing the filter, in rank order.
    items: Vec<Item>,
    /// Live items, filtered or not.
    count: usize,
}

impl Lane {
    fn is_orphan(&self) -> bool {
        self.col.key == ORPHAN
    }
}

fn by_rank(a: &Item, b: &Item) -> Ordering {
    a.rank.total_cmp(&b.rank).then(a.id.cmp(&b.id))
}

/// `query` is trimmed and lowercase; `#12` matches only that id.
fn matches(it: &Item, query: &str) -> bool {
    let id = format!("#{}", it.id);
    if let Some(n) = query.strip_prefix('#')
        && !n.is_empty()
        && n.bytes().all(|b| b.is_ascii_digit())
    {
        return id == query;
    }
    let mut text = [&it.title, &it.description, &it.note, &id]
        .map(String::as_str)
        .join("\n");
    for l in &it.links {
        text += &format!("\n{} {}", l.text(), l.url);
    }
    text.to_lowercase().contains(query)
}

fn lanes(data: &BoardWithItems, show_hidden: bool, query: &str) -> Vec<Lane> {
    let columns = &data.board.columns;
    let lane = |col: Column, belongs: &dyn Fn(&Item) -> bool| {
        let mut items: Vec<Item> = data.items.iter().filter(|i| belongs(i)).cloned().collect();
        let count = items.iter().filter(|i| !i.deleted).count();
        items.retain(|i| matches(i, query));
        items.sort_by(by_rank);
        Lane { col, items, count }
    };
    let mut out: Vec<Lane> = columns
        .iter()
        .filter(|c| show_hidden || !c.hidden)
        .map(|c| lane(c.clone(), &|i| i.status == c.key))
        .collect();
    let is_orphan = |i: &Item| !columns.iter().any(|c| c.key == i.status);
    if data.items.iter().any(is_orphan) {
        let col = Column {
            key: ORPHAN.into(),
            name: "Unknown status".into(),
            ..Default::default()
        };
        out.push(lane(col, &is_orphan));
    }
    out
}

/// Where a drop would land: before a card, or at the end of the lane.
#[derive(Clone, PartialEq)]
struct DropTarget {
    status: String,
    before_id: Option<i64>,
}

/// The rank for `it` at `target` until the server answers, or None if nothing would change.
fn optimistic_rank(items: &[Item], it: &Item, target: &DropTarget) -> Option<f64> {
    let mut lane: Vec<&Item> = items
        .iter()
        .filter(|i| i.status == target.status && !i.deleted)
        .collect();
    lane.sort_by(|a, b| by_rank(a, b));
    if let Some(pos) = lane.iter().position(|i| i.id == it.id) {
        if lane.get(pos + 1).map(|i| i.id) == target.before_id {
            return None;
        }
        lane.remove(pos);
    }
    let idx = match target.before_id {
        Some(id) => lane.iter().position(|i| i.id == id)?,
        None => lane.len(),
    };
    let prev = idx.checked_sub(1).map(|i| lane[i].rank);
    let next = lane.get(idx).map(|i| i.rank);
    Some(match (prev, next) {
        (Some(p), Some(n)) => (p + n) / 2.0,
        (None, Some(n)) => n - 1.0,
        (Some(p), None) => p + 1.0,
        (None, None) => 1.0,
    })
}

#[derive(Clone, Copy)]
struct Drag {
    ctx: BoardCtx,
    id: RwSignal<Option<i64>>,
    target: RwSignal<Option<DropTarget>>,
}

impl Drag {
    fn over(self, e: ev::DragEvent, lane: &Lane, body: NodeRef<Div>, multi: bool) {
        let (Some(id), Some(body)) = (self.id.get_untracked(), body.get_untracked()) else {
            return;
        };
        if lane.is_orphan() {
            return;
        }
        e.prevent_default();
        if let Some(dt) = e.data_transfer() {
            dt.set_drop_effect("move");
        }
        // Deleted cards (shown via the toggle) are not drop targets: the server ranks only
        // live items, so before_id must reference one.
        let skip: HashSet<i64> = lane
            .items
            .iter()
            .filter(|i| i.deleted)
            .map(|i| i.id)
            .chain([id])
            .collect();
        let nodes = body
            .query_selector_all("[data-item-id]")
            .expect("valid selector");
        let cards: Vec<CardBox> = (0..nodes.length())
            .filter_map(|i| nodes.item(i)?.dyn_into::<Element>().ok())
            .filter_map(|el| {
                let id = el.get_attribute("data-item-id")?.parse().ok()?;
                let r = el.get_bounding_client_rect();
                Some(CardBox {
                    id,
                    left: r.left(),
                    top: r.top(),
                    width: r.width(),
                    height: r.height(),
                })
            })
            .filter(|c| !skip.contains(&c.id))
            .collect();
        let (x, y) = (e.client_x().into(), e.client_y().into());
        let target = Some(DropTarget {
            status: lane.col.key.clone(),
            before_id: drop_before(&cards, x, y, multi),
        });
        if self.target.get_untracked() != target {
            self.target.set(target);
        }
    }

    fn end(self) {
        self.id.set(None);
        self.target.set(None);
    }

    fn drop(self) {
        let (id, target) = (self.id.get_untracked(), self.target.get_untracked());
        self.end();
        let query = self.ctx.query;
        let (Some(id), Some(target), Some(before)) = (id, target, query.data.get_untracked())
        else {
            return;
        };
        let Some(it) = before.items.iter().find(|i| i.id == id) else {
            return;
        };
        let Some(rank) = optimistic_rank(&before.items, it, &target) else {
            return;
        };
        self.ctx.upsert(Item {
            status: target.status.clone(),
            rank,
            ..it.clone()
        });
        spawn_local(async move {
            // Moves don't send base_rev: the server applies only status/rank on top of the
            // current revision, so a concurrent text edit can't be lost.
            let patch = ItemPatch {
                mv: Some(Move {
                    status: target.status,
                    before_id: target.before_id,
                }),
                ..Default::default()
            };
            match api::patch_item(id, &patch).await {
                Ok(it) => self.ctx.upsert(it),
                Err(e) => {
                    query.data.set(Some(before));
                    report_error(&e);
                    query.refetch();
                }
            }
        });
    }
}

/// The content width of `node`, tracked while the view is mounted.
fn content_width(node: NodeRef<Main>) -> RwSignal<f64> {
    let width = RwSignal::new(0.0);
    let on_resize = Closure::<dyn Fn(js_sys::Array)>::new(move |entries: js_sys::Array| {
        let entry: ResizeObserverEntry = entries.get(0).unchecked_into();
        width.set(entry.content_rect().width());
    });
    let observer = ResizeObserver::new(on_resize.as_ref().unchecked_ref())
        .expect("ResizeObserver is constructible");
    let observer = StoredValue::new_local((observer, on_resize));
    node.on_load(move |el| observer.with_value(|(o, _)| o.observe(&el)));
    on_cleanup(move || {
        observer.try_with_value(|(o, _)| o.disconnect());
    });
    width
}

#[component]
pub fn BoardView() -> impl IntoView {
    let params = use_params_map();
    let slug = Memo::new(move |_| params.read().get("slug").unwrap_or_default());
    let show_deleted = RwSignal::new(false);
    let show_hidden = RwSignal::new(false);
    let query = Query::new(move || api::board(slug.get(), show_deleted.get()));
    let board = Memo::new(move |_| query.data.with(|d| d.as_ref().map(|d| d.board.clone())));
    let columns = Memo::new(move |_| board.get().map(|b| b.columns).unwrap_or_default());
    let ctx = BoardCtx {
        slug,
        query,
        board,
        columns,
        adding_in: RwSignal::new(None),
        new_title: RwSignal::new(String::new()),
        adding: RwSignal::new(false),
    };
    provide_context(ctx);

    Effect::new(move || {
        document().set_title(&match board.get() {
            Some(b) => format!("{} · brd", b.name),
            None => "brd".into(),
        });
    });
    on_cleanup(|| document().set_title("brd"));

    let filter = RwSignal::new(String::new());
    let lanes = Memo::new(move |_| {
        let q = filter.get().trim().to_lowercase();
        query.data.with(|d| match d {
            Some(d) => lanes(d, show_hidden.get(), &q),
            None => vec![],
        })
    });
    let lane_count = Memo::new(move |_| lanes.read().len());
    let main = NodeRef::new();
    let width = content_width(main);
    let layout = Memo::new(move |_| {
        let counts: Vec<usize> = lanes.read().iter().map(|l| l.items.len()).collect();
        lane_layout(width.get(), &counts)
    });
    let drag = Drag {
        ctx,
        id: RwSignal::new(None),
        target: RwSignal::new(None),
    };

    let filter_input = NodeRef::<Input>::new();
    on_window_key(move |e| {
        if e.key() == "/" && !within(e.target(), "input, textarea, select, [contenteditable]") {
            e.prevent_default();
            if let Some(el) = filter_input.get_untracked() {
                let _ = el.focus();
            }
        }
    });

    let lane_view = move |i: usize| {
        // The default only shows for a moment while a removed last lane goes away.
        let lane = Memo::new(move |_| lanes.read().get(i).cloned().unwrap_or_default());
        let subs = Memo::new(move |_| layout.read().subs.get(i).copied().unwrap_or(1));
        let width = move || format!("{}px", lane_width(subs.get(), layout.read().card_w));
        view! { <LaneView lane subs width=Signal::derive(width) drag /> }
    };

    view! {
        <div class="page board-page">
            <header class="topbar">
                <A href="/" attr:class="brand">
                    "brd"
                </A>
                <span class="crumb-sep">"/"</span>
                <span class="crumb">
                    {move || board.get().map_or_else(|| slug.get(), |b| b.name)}
                </span>
                <Show when=move || board.get().is_some_and(|b| b.archived)>
                    <span class="tag">"archived"</span>
                </Show>
                <span class="spacer" />
                <input
                    node_ref=filter_input
                    class="filter"
                    placeholder="Filter  /"
                    prop:value=filter
                    on:input:target=move |e| filter.set(e.target().value())
                    on:keydown:target=move |e| {
                        if e.key() == "Escape" {
                            filter.set(String::new());
                            let _ = e.target().blur();
                        }
                    }
                />
                <Show when=move || columns.read().iter().any(|c| c.hidden)>
                    <label class="toggle" title="Show columns marked hidden (e.g. Archived)">
                        <input
                            type="checkbox"
                            prop:checked=show_hidden
                            on:change:target=move |e| show_hidden.set(e.target().checked())
                        />
                        "hidden columns"
                    </label>
                </Show>
                <label class="toggle" title="Show deleted items">
                    <input
                        type="checkbox"
                        prop:checked=show_deleted
                        on:change:target=move |e| show_deleted.set(e.target().checked())
                    />
                    "deleted"
                </label>
                <A href=move || format!("/b/{}/settings", slug.get()) attr:class="button ghost small">
                    "Settings"
                </A>
                <span
                    class="live"
                    class:on=api::connected
                    title=|| {
                        if api::connected() {
                            "Live updates connected"
                        } else {
                            "Live updates disconnected"
                        }
                    }
                />
            </header>

            {move || {
                query
                    .load_error()
                    .map(|e| {
                        view! {
                            <div class="empty">
                                <p class="error">{e}</p>
                                <A href="/">"Back to boards"</A>
                            </div>
                        }
                    })
            }}

            <main class="lanes" node_ref=main on:dragend=move |_| drag.end()>
                // Lanes are keyed by position, so a refetch keeps their DOM and scroll.
                <For each=move || 0..lane_count.get() key=|i| *i children=lane_view />
            </main>
            <Outlet />
        </div>
    }
}

#[component]
fn LaneView(
    lane: Memo<Lane>,
    subs: Memo<usize>,
    width: Signal<String>,
    drag: Drag,
) -> impl IntoView {
    let nav = use_navigate();
    let slug = drag.ctx.slug;
    let body = NodeRef::new();
    let is_target = Memo::new(move |_| {
        let lane = lane.read();
        drag.target
            .with(|t| t.as_ref().is_some_and(|t| t.status == lane.col.key))
    });
    // Card carrying the drop indicator: before it, or after the lane's last card.
    let mark = Memo::new(move |_| {
        if !is_target.get() {
            return None;
        }
        if let Some(id) = drag.target.get()?.before_id {
            return Some((id, "before"));
        }
        let dragged = drag.id.get();
        let lane = lane.read();
        let last = lane
            .items
            .iter()
            .rfind(|i| !i.deleted && Some(i.id) != dragged)?;
        Some((last.id, "after"))
    });
    let limit = move || lane.read().col.wip_limit;
    let count = move || match limit() {
        Some(n) => format!("{}/{n}", lane.read().count),
        None => lane.read().count.to_string(),
    };
    let key = Memo::new(move |_| lane.read().col.key.clone());
    let is_orphan = Memo::new(move |_| lane.read().is_orphan());
    view! {
        <section
            class="lane"
            class:drop-target=is_target
            class:over-wip=move || limit().is_some_and(|n| lane.read().count > n as usize)
            class:orphan=is_orphan
            class:hidden=move || lane.read().col.hidden
            class:multi=move || { subs.get() > 1 }
            style:width=width
            style=("--sub", move || subs.get().to_string())
            style=("--col", move || lane.read().col.color.clone())
            on:dragover=move |e| drag.over(e, &lane.read_untracked(), body, subs.get_untracked() > 1)
            on:drop=move |e| {
                e.prevent_default();
                drag.drop();
            }
        >
            <div class="lane-head">
                <span class="lane-dot" />
                <span class="lane-name">{move || lane.read().col.name.clone()}</span>
                <Show when=move || lane.read().col.hidden>
                    <span
                        class="lane-hidden"
                        title="Hidden column: left out of the board unless “hidden columns” is on"
                    >
                        "hidden"
                    </span>
                </Show>
                <span
                    class="lane-count"
                    title=move || limit().map(|n| format!("Work-in-progress limit: {n}"))
                >
                    {count}
                </span>
                <span class="spacer" />
                <Show when=move || !is_orphan.get()>
                    <button
                        class="icon"
                        title="Add item"
                        on:click=move |_| {
                            let key = Some(key.get_untracked());
                            drag.ctx
                                .adding_in
                                .update(|a| *a = if *a == key { None } else { key })
                        }
                    >
                        "+"
                    </button>
                </Show>
            </div>
            <div class="lane-body" node_ref=body>
                <Show when=move || drag.ctx.adding_in.get().is_some_and(|k| k == key.get())>
                    <QuickAdd ctx=drag.ctx status=key />
                </Show>
                <For each=move || lane.get().items key=|it| it.id let:it>
                    {
                        let id = it.id;
                        let nav = nav.clone();
                        // Keeps the last state while a moved card's old element goes away.
                        let item = Memo::new(move |prev: Option<&Item>| {
                            let found = lane.read().items.iter().find(|i| i.id == id).cloned();
                            found.or_else(|| prev.cloned()).unwrap_or_else(|| it.clone())
                        });
                        let open = move || {
                            let path = format!("/b/{}/i/{id}", slug.get_untracked());
                            nav(&path, Default::default());
                        };
                        let mark = Signal::derive(move || {
                            mark.get().filter(|(at, _)| *at == id).map(|(_, side)| side)
                        });
                        view! { <Card item mark dragged=drag.id on_open=open /> }
                    }
                </For>
            </div>
        </section>
    }
}

#[component]
fn Card(
    item: Memo<Item>,
    mark: Signal<Option<&'static str>>,
    dragged: RwSignal<Option<i64>>,
    on_open: impl Fn() + Clone + 'static,
) -> impl IntoView {
    let id = item.read_untracked().id;
    let note = Memo::new(move |_| {
        let note = item.read().note.trim().lines().next().map(str::to_string);
        note.unwrap_or_default()
    });
    let links = Memo::new(move |_| item.read().links.clone());
    let open = on_open.clone();
    view! {
        <article
            class="card"
            class:dragging=move || dragged.get() == Some(id)
            class:deleted=move || item.read().deleted
            class:drop-before=move || mark.get() == Some("before")
            class:drop-after=move || mark.get() == Some("after")
            data-item-id=id
            draggable=move || (!item.read().deleted).to_string()
            tabindex="0"
            on:dragstart=move |e| {
                if let Some(dt) = e.data_transfer() {
                    let _ = dt.set_data("text/plain", &id.to_string());
                    dt.set_effect_allowed("move");
                }
                dragged.set(Some(id));
            }
            on:click=move |_| on_open()
            on:keydown=move |e| {
                if e.key() == "Enter" {
                    open();
                }
            }
        >
            <div class="card-title">{move || item.read().title.clone()}</div>
            <Show when=move || !note.read().is_empty()>
                <div class="card-note">{note}</div>
            </Show>
            <div class="card-foot">
                <span class="card-id mono">{format!("#{id}")}</span>
                {move || links.get().into_iter().map(|link| view! { <LinkChip link /> }).collect_view()}
            </div>
        </article>
    }
}

/// Inline input at the top of a lane, toggled by the lane's "+".
#[component]
fn QuickAdd(ctx: BoardCtx, status: Memo<String>) -> impl IntoView {
    let (title, busy) = (ctx.new_title, ctx.adding);
    let input = NodeRef::new();
    focus_on_mount::<Input>(input);
    let submit = move || {
        let new = NewItem {
            title: title.get_untracked().trim().to_string(),
            status: Some(status.get_untracked()),
            ..Default::default()
        };
        if new.title.is_empty() || busy.get_untracked() {
            return;
        }
        busy.set(true);
        let slug = ctx.slug.get_untracked();
        spawn_local(async move {
            match api::create_item(&slug, &new).await {
                Ok(it) => {
                    ctx.upsert(it);
                    title.set(String::new());
                }
                Err(e) => report_error(&e),
            }
            busy.set(false);
        });
    };
    // The input also blurs while it is being removed, when `title` is already gone.
    let on_blur = move |_| {
        if title
            .try_get_untracked()
            .is_some_and(|t| t.trim().is_empty())
        {
            ctx.adding_in.set(None);
        }
    };
    view! {
        <div class="quick-add">
            <input
                node_ref=input
                placeholder="Title — Enter to add, Esc to close"
                prop:value=title
                readonly=busy
                on:input:target=move |e| title.set(e.target().value())
                on:keydown=move |e| match e.key().as_str() {
                    "Enter" => submit(),
                    "Escape" => ctx.adding_in.set(None),
                    _ => {}
                }
                on:blur=on_blur
            />
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: i64, status: &str, rank: f64) -> Item {
        Item {
            id,
            rev: 1,
            board_id: 1,
            title: format!("Item {id}"),
            description: String::new(),
            status: status.into(),
            note: String::new(),
            rank,
            deleted: false,
            created_at: String::new(),
            updated_at: String::new(),
            updated_by: String::new(),
            links: vec![],
        }
    }

    #[test]
    fn filter_matches() {
        let it = item(12, "todo", 1.0);
        assert!(matches(&it, "") && matches(&it, "item") && matches(&it, "#12"));
        assert!(!matches(&it, "#1") && !matches(&it, "other"));
    }

    #[test]
    fn lanes_split_filter_and_collect_orphans() {
        let col = |key: &str, hidden| Column {
            key: key.into(),
            hidden,
            ..Default::default()
        };
        let data = BoardWithItems {
            board: Board {
                id: 1,
                rev: 1,
                slug: "b".into(),
                name: "B".into(),
                columns: vec![col("todo", false), col("old", true)],
                archived: false,
                created_at: String::new(),
                updated_at: String::new(),
            },
            items: vec![
                item(1, "todo", 2.0),
                item(2, "todo", 1.0),
                item(3, "gone", 1.0),
            ],
        };
        let shape = |hidden, q| -> Vec<(String, Vec<i64>, usize)> {
            lanes(&data, hidden, q)
                .into_iter()
                .map(|l| (l.col.key, l.items.iter().map(|i| i.id).collect(), l.count))
                .collect()
        };
        assert_eq!(
            shape(false, ""),
            [("todo".into(), vec![2, 1], 2), (ORPHAN.into(), vec![3], 1)]
        );
        assert_eq!(shape(true, "#1")[0], ("todo".into(), vec![1], 2));
        assert_eq!(shape(true, "")[1], ("old".into(), vec![], 0));
    }

    #[test]
    fn optimistic_ranks() {
        let items = [item(1, "a", 1.0), item(2, "a", 2.0), item(3, "b", 5.0)];
        let rank = |id: usize, status: &str, before_id| {
            let target = DropTarget {
                status: status.into(),
                before_id,
            };
            optimistic_rank(&items, &items[id - 1], &target)
        };
        // Dropped back in place.
        assert_eq!(rank(1, "a", Some(2)), None);
        assert_eq!(rank(2, "a", None), None);
        assert_eq!(rank(1, "a", None), Some(3.0));
        assert_eq!(rank(2, "a", Some(1)), Some(0.0));
        assert_eq!(rank(3, "a", Some(2)), Some(1.5));
        assert_eq!(rank(1, "empty", None), Some(1.0));
        // The card to drop before is gone.
        assert_eq!(rank(1, "b", Some(99)), None);
    }
}
