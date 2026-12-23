//! What the page holds: the boards as last read, where the cursor is, what is open. Reads replace
//! data in place, so a refetch never moves the cursor, the scroll or text half typed.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use brd_model::*;
use leptos::ev::MouseEvent;
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::NavigateOptions;
use leptos_router::hooks::{use_location, use_navigate};

use crate::groups::{self, Layout, Line, Section, Sel, section};
use crate::keys::Ctx;
use crate::mode::Mode;
use crate::undo::Done;
use crate::{api, moves};

/// Panels, in Tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    List,
    Item,
    Side,
}

/// What the second panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Beside {
    Diff,
    Activity,
}

/// A board as last read. Rows that didn't change keep their allocation.
#[derive(Debug, PartialEq)]
pub struct Loaded {
    pub board: Board,
    pub rows: Vec<Arc<Row>>,
    pub sync: Vec<SourceState>,
    pub people: Vec<Person>,
}

impl Loaded {
    pub fn row(&self, id: i64) -> Option<&Arc<Row>> {
        self.rows.iter().find(|r| r.id == id)
    }
}

/// The last thing done or refused, on the command line.
#[derive(Debug, Clone, PartialEq)]
pub struct Said {
    pub words: String,
    pub bad: bool,
    pub undo: bool,
}

/// `/b/:slug` and `/b/:slug/i/:id`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Place {
    pub slug: String,
    pub item: Option<i64>,
}

impl Place {
    pub fn parse(path: &str) -> Self {
        let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        match parts[..] {
            ["b", slug] => Self {
                slug: slug.into(),
                item: None,
            },
            ["b", slug, "i", id] => Self {
                slug: slug.into(),
                item: id.parse().ok(),
            },
            _ => Self::default(),
        }
    }
    pub fn path(&self) -> String {
        match self.item {
            Some(id) => format!("/b/{}/i/{id}", self.slug),
            None => format!("/b/{}", self.slug),
        }
    }
}

type Navigate = Box<dyn Fn(&str, NavigateOptions) + Send + Sync>;

#[derive(Clone, Copy)]
pub struct App {
    /// Milliseconds since the epoch, moving on every few seconds.
    pub now: RwSignal<f64>,
    pub place: Memo<Place>,
    pub boards: RwSignal<Vec<BoardSummary>>,
    pub view: RwSignal<Option<Arc<Loaded>>>,
    pub load_error: RwSignal<Option<String>>,
    pub live: RwSignal<bool>,
    pub syncing: RwSignal<bool>,
    details: RwSignal<HashMap<i64, Arc<Detail>>>,

    pub layout: RwSignal<Layout>,
    /// The filter as typed.
    pub filter: RwSignal<String>,
    pub lines: Memo<Vec<Line>>,
    pub sel: RwSignal<Option<Sel>>,
    pub pane: RwSignal<Pane>,
    pub beside: RwSignal<Option<Beside>>,
    /// The first `=` on a description someone else wrote, waiting for the second.
    pub armed: RwSignal<bool>,

    pub mode: RwSignal<Option<Mode>>,
    pub text: RwSignal<String>,
    pub hot: RwSignal<usize>,
    /// People found in Jira for what is typed.
    pub found: RwSignal<Vec<Person>>,
    /// `g` was pressed.
    pub going: RwSignal<bool>,
    pub map: RwSignal<bool>,
    pub said: RwSignal<Option<Said>>,
    pub done: RwSignal<Vec<Done>>,

    /// Text left in a prompt by Esc, by prompt and item.
    pub drafts: StoredValue<HashMap<String, String>>,
    cache: StoredValue<HashMap<String, Arc<Loaded>>>,
    cursors: StoredValue<HashMap<String, Sel>>,
    /// An item to show even if its group is folded.
    wanted: StoredValue<Option<i64>>,
    expected: StoredValue<Option<i64>>,
    /// The item just acted on, and the first read that will show the result.
    moved: StoredValue<Option<(i64, u64)>>,
    round: StoredValue<u64>,
    busy: StoredValue<bool>,
    again: StoredValue<bool>,
    navigate: StoredValue<Navigate>,
}

pub fn use_app() -> App {
    expect_context()
}

fn storage() -> Option<web_sys::Storage> {
    window().local_storage().ok().flatten()
}

impl App {
    /// Must run inside the router.
    pub fn provide() -> Self {
        let path = use_location().pathname;
        let navigate = use_navigate();
        let view = RwSignal::new(None::<Arc<Loaded>>);
        let layout = RwSignal::new(Layout::default());
        let app = Self {
            now: RwSignal::new(js_sys::Date::now()),
            place: Memo::new(move |_| Place::parse(&path.get())),
            boards: RwSignal::new(vec![]),
            view,
            load_error: RwSignal::new(None),
            live: RwSignal::new(true),
            syncing: RwSignal::new(false),
            details: RwSignal::default(),
            layout,
            filter: RwSignal::default(),
            lines: Memo::new(move |_| {
                let layout = layout.get();
                view.with(|v| {
                    v.as_ref()
                        .map_or(vec![], |v| groups::lines(&v.rows, &layout))
                })
            }),
            sel: RwSignal::new(None),
            pane: RwSignal::new(Pane::List),
            beside: RwSignal::new(None),
            armed: RwSignal::new(false),
            mode: RwSignal::new(None),
            text: RwSignal::default(),
            hot: RwSignal::new(0),
            found: RwSignal::default(),
            going: RwSignal::new(false),
            map: RwSignal::new(false),
            said: RwSignal::new(None),
            done: RwSignal::default(),
            drafts: StoredValue::default(),
            cache: StoredValue::default(),
            cursors: StoredValue::default(),
            wanted: StoredValue::new(None),
            expected: StoredValue::new(None),
            moved: StoredValue::new(None),
            round: StoredValue::new(0),
            busy: StoredValue::new(false),
            again: StoredValue::new(false),
            navigate: StoredValue::new(Box::new(navigate)),
        };
        provide_context(app);
        app.follow_url();
        app.keep_cursor();
        app.read_detail_of_cursor();
        api::listen(move || app.refresh(), move |on| app.live.set(on));
        let tick = move || app.now.set(js_sys::Date::now());
        let _ = set_interval_with_handle(tick, Duration::from_secs(10));
        app
    }

    pub fn navigate(self, to: &Place, replace: bool) {
        if *to == self.place.get_untracked() {
            return;
        }
        let options = NavigateOptions {
            replace,
            scroll: false,
            ..Default::default()
        };
        self.navigate.with_value(|go| go(&to.path(), options));
    }

    /// Follows a link in place; with a modifier it stays the browser's.
    pub fn follow(self, to: Place) -> impl Fn(MouseEvent) + Clone + 'static {
        move |e| {
            if !(e.meta_key() || e.ctrl_key() || e.shift_key() || e.alt_key()) {
                e.prevent_default();
                self.navigate(&to, false);
            }
        }
    }

    /// The URL says which board and item; `/` is the board used last.
    fn follow_url(self) {
        Effect::new(move |before: Option<Place>| {
            let at = self.place.get();
            if at.slug.is_empty() {
                let last = storage().and_then(|s| s.get_item("brd.board").ok().flatten());
                let known = |s: &String| self.boards.with(|b| b.iter().any(|b| b.board.slug == *s));
                let first = || {
                    self.boards
                        .with(|b| b.first().map(|b| b.board.slug.clone()))
                };
                if let Some(slug) = last.filter(known).or_else(first) {
                    self.navigate(&Place { slug, item: None }, true);
                }
                return at;
            }
            if before.as_ref().is_none_or(|b| b.slug != at.slug) {
                if let (Some(b), Some(sel)) = (&before, self.sel.get_untracked()) {
                    (self.cursors).update_value(|c| _ = c.insert(b.slug.clone(), sel));
                }
                self.sel
                    .set(self.cursors.with_value(|c| c.get(&at.slug).copied()));
                self.view
                    .set(self.cache.with_value(|c| c.get(&at.slug).cloned()));
                self.load_error.set(None);
                if let Some(s) = storage() {
                    let _ = s.set_item("brd.board", &at.slug);
                }
                self.refresh();
            }
            match at.item {
                Some(id) if self.sel.get_untracked() != Some(Sel::Item(id)) => {
                    self.wanted.set_value(Some(id));
                    self.sel.set(Some(Sel::Item(id)));
                    if self.view.with_untracked(Option::is_some) {
                        let lines = self.lines.get_untracked();
                        self.settle(&lines, &lines);
                    }
                }
                None => {
                    self.beside.set(None);
                    self.pane.set(Pane::List);
                }
                _ => {}
            }
            at
        });
    }

    /// When the line under the cursor goes, the cursor takes the one that took its place.
    fn keep_cursor(self) {
        Effect::new(move |before: Option<Vec<Line>>| {
            let lines = self.lines.get();
            if self.view.with_untracked(Option::is_some) {
                self.settle(before.as_deref().unwrap_or_default(), &lines);
            }
            lines
        });
    }

    fn settle(self, before: &[Line], lines: &[Line]) {
        let sel = self.sel.get_untracked();
        if sel.is_some() && lines.iter().any(|l| l.sel() == sel) {
            return self.wanted.set_value(None);
        }
        let Some(gone) = sel else {
            return self.place(groups::step(lines, None, 0));
        };
        let Sel::Item(id) = gone else {
            return self.place(groups::after(before, lines, gone));
        };
        match untrack(|| self.row_of(id)) {
            // In a folded group. Unfolding it runs this again, with the line there.
            Some(r) if self.wanted.get_value() == Some(id) => {
                self.filter.set(String::new());
                self.layout.update(|l| {
                    l.filter = Filter::default();
                    match section(&r) {
                        Section::Aside => l.aside = true,
                        _ => l.queue = true,
                    }
                });
            }
            Some(_) => self.place(groups::after(before, lines, gone)),
            // Deleted, or merged into another: back to the list.
            None => {
                self.wanted.set_value(None);
                self.sel.set(groups::after(before, lines, gone));
                let slug = self.slug();
                self.navigate(&Place { slug, item: None }, true);
            }
        }
    }

    fn read_detail_of_cursor(self) {
        Effect::new(move || {
            let Some(id) = self.at() else { return };
            set_timeout(
                move || {
                    if self.at_now() == Some(id) {
                        self.read_detail(id);
                    }
                },
                // Not for every line passed on the way.
                Duration::from_millis(60),
            );
        });
    }

    fn read_detail(self, id: i64) {
        spawn_local(async move {
            if let Ok(d) = api::detail(id).await {
                let same =
                    (self.details).with_untracked(|all| all.get(&id).is_some_and(|old| **old == d));
                if !same {
                    self.details.update(|all| _ = all.insert(id, Arc::new(d)));
                }
            }
        });
    }

    /// Everything whose change redraws part of a panel.
    pub fn track_drawn(self) {
        self.view.track();
        self.sel.track();
        self.details.track();
    }

    pub fn detail(self, id: i64) -> Option<Arc<Detail>> {
        self.details.with(|all| all.get(&id).cloned())
    }

    pub async fn detail_now(self, id: i64) -> api::Result<Arc<Detail>> {
        match self.details.with_untracked(|all| all.get(&id).cloned()) {
            Some(d) => Ok(d),
            None => api::detail(id).await.map(Arc::new),
        }
    }

    /// Read everything on screen again. Calls made while a read is under way make one more.
    pub fn refresh(self) {
        if self.busy.get_value() {
            return self.again.set_value(true);
        }
        self.busy.set_value(true);
        spawn_local(async move {
            loop {
                self.again.set_value(false);
                self.round.update_value(|n| *n += 1);
                let round = self.round.get_value();
                let slug = self.place.with_untracked(|p| p.slug.clone());
                if !slug.is_empty() {
                    let got = api::view(&slug).await;
                    if self.place.with_untracked(|p| p.slug == slug) {
                        match got {
                            Ok(v) => self.arrived(v, round),
                            Err(e) => self.load_error.set(Some(e.to_string())),
                        }
                        if let Some(id) = self.at_now() {
                            self.read_detail(id);
                        }
                    }
                }
                if let Ok(b) = api::boards().await
                    && self.boards.with_untracked(|old| *old != b)
                {
                    self.boards.set(b);
                }
                if !self.again.get_value() {
                    break;
                }
            }
            self.busy.set_value(false);
        });
    }

    fn arrived(self, v: BoardView, round: u64) {
        self.now.set(js_sys::Date::now());
        self.load_error.set(None);
        let old = self.view.get_untracked();
        let rows = (v.rows.into_iter())
            .map(|r| match old.as_ref().and_then(|o| o.row(r.id)) {
                Some(same) if **same == r => same.clone(),
                _ => Arc::new(r),
            })
            .collect();
        let new = Arc::new(Loaded {
            board: v.board,
            rows,
            sync: v.sync,
            people: v.people,
        });
        self.cache
            .update_value(|c| _ = c.insert(new.board.slug.clone(), new.clone()));
        if old.as_ref() == Some(&new) {
            return;
        }
        let before = self.lines.get_untracked();
        self.view.set(Some(new.clone()));
        if let Some(id) = self.expected.get_value()
            && new.row(id).is_some()
        {
            self.expected.set_value(None);
            return self.show(id);
        }
        // The item just acted on keeps the cursor while any of its moves are still yours.
        if let Some((id, from)) = self.moved.get_value()
            && round >= from
        {
            self.moved.set_value(None);
            let over = new.row(id).is_none_or(|r| !moves::mine(r));
            if over && self.sel.get_untracked() == Some(Sel::Item(id)) {
                let after = self.lines.get_untracked();
                self.place(groups::after(&before, &after, Sel::Item(id)));
            }
        }
    }

    // ---- the cursor ----

    /// The item under the cursor. Tracks.
    pub fn at(self) -> Option<i64> {
        match self.sel.get() {
            Some(Sel::Item(id)) => Some(id),
            _ => None,
        }
    }

    pub fn at_now(self) -> Option<i64> {
        untrack(|| self.at())
    }

    pub fn row_of(self, id: i64) -> Option<Arc<Row>> {
        self.view.with(|v| v.as_ref()?.row(id).cloned())
    }

    /// The row under the cursor. Tracks.
    pub fn row(self) -> Option<Arc<Row>> {
        self.row_of(self.at()?)
    }

    pub fn row_now(self) -> Option<Arc<Row>> {
        untrack(|| self.row())
    }

    /// Put the cursor somewhere, and the open item with it.
    fn place(self, to: Option<Sel>) {
        if self.sel.get_untracked() != to {
            self.sel.set(to);
            self.armed.set(false);
        }
        let at = self.place.get_untracked();
        if let (Some(Sel::Item(id)), Some(_)) = (to, at.item) {
            let item = Some(id);
            self.navigate(&Place { item, ..at }, true);
        }
    }

    pub fn go(self, to: Option<Sel>) {
        self.moved.set_value(None);
        self.place(to);
    }

    /// Show an item wherever it is, once it is read.
    pub fn show(self, id: i64) {
        self.wanted.set_value(Some(id));
        self.go(Some(Sel::Item(id)));
        let lines = self.lines.get_untracked();
        self.settle(&lines, &lines);
    }

    /// An item just made: the cursor goes there once it is read.
    pub fn expect(self, id: i64) {
        self.expected.set_value(Some(id));
    }

    pub fn acted_on(self, id: i64) {
        let round = self.round.get_value() + 1;
        if self.at_now() == Some(id) {
            self.moved.set_value(Some((id, round)));
        }
    }

    pub fn open(self, id: Option<i64>) {
        let at = self.place.get_untracked();
        if id.is_none() || at.item.is_none() {
            self.navigate(&Place { item: id, ..at }, false);
        }
    }

    pub fn slug(self) -> String {
        self.place.with_untracked(|p| p.slug.clone())
    }

    /// The item whose panel is open.
    pub fn opened(self) -> Option<i64> {
        self.place.with_untracked(|p| p.item)
    }

    /// The board's Jira site. Tracks.
    pub fn site(self) -> Option<String> {
        self.view
            .with(|v| Some(v.as_ref()?.board.sources.jira.as_ref()?.site.clone()))
    }

    /// Whether a key applies here and now. Tracks.
    pub fn applies(self, f: fn(&Ctx) -> bool) -> bool {
        let undo = self.done.with(|d| !d.is_empty());
        self.view.with(|v| {
            let row = match (self.sel.get(), v) {
                (Some(Sel::Item(id)), Some(v)) => v.row(id),
                _ => None,
            };
            f(&Ctx {
                row: row.map(|r| &**r),
                jira: v.as_ref().and_then(|v| v.board.sources.jira.as_ref()),
                undo,
            })
        })
    }

    pub fn say(self, words: impl Into<String>) {
        self.said.set(Some(Said {
            words: words.into(),
            bad: false,
            undo: false,
        }));
    }

    pub fn complain(self, words: impl Into<String>) {
        self.said.set(Some(Said {
            words: words.into(),
            bad: true,
            undo: false,
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_round_trip() {
        for path in ["/b/on-call", "/b/on-call/i/86"] {
            assert_eq!(Place::parse(path).path(), path);
        }
        assert_eq!(Place::parse("/"), Place::default());
        assert_eq!(Place::parse("/b/x/i/what").item, None);
    }
}
