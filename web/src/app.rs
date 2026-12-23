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

use crate::groups::{self, Filters, Layout, Line, Section, Sel, section};
use crate::keys::{self, Act, Ctx};
use crate::mode::{Mode, Pick, Steps};
use crate::moves::{self, Target};
use crate::settle::{Ready, Shown};
use crate::undo::Done;
use crate::{api, dom, news};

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

/// The item a message is about, to drop it once something else happens there.
struct About {
    item: Option<i64>,
    /// The first read that shows what the message tells of.
    from: u64,
    /// Its moves by then.
    then: Option<Vec<Next>>,
}

/// An item you acted on: the cursor leaves it when none of its moves is yours any more.
struct Leaving {
    item: i64,
    /// The list when you acted: the next item is the one below where this one was.
    lines: Vec<Line>,
    /// The first read that will show the result, once the write is in.
    from: Option<u64>,
    /// Not before Jira has answered.
    settled: bool,
}

/// An item to put the cursor on once it is read.
struct Expected {
    item: i64,
    from: u64,
    /// Even if its group must be unfolded for it.
    unfold: bool,
}

/// A write on its way to Jira, to tell how it ended.
pub struct Sent {
    pub op: i64,
    pub item: i64,
    pub from: u64,
    pub end: End,
}

pub enum End {
    /// It showed at once, so only a refusal is news.
    Shown,
    Retried(Box<Done>),
    /// It gives the item its key.
    Ticket,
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

/// The highlighted choice, and those with keys of their own.
type Offered = (Option<Pick>, Vec<(String, Pick)>);

/// The item, its fields that differ and both descriptions.
type Difference = (i64, Vec<Drift>, Option<Projection>);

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
    filters: RwSignal<Filters>,
    pub lines: Memo<Vec<Line>>,
    pub sel: RwSignal<Option<Sel>>,
    pub pane: RwSignal<Pane>,
    pub beside: RwSignal<Option<Beside>>,
    /// The first `=` on a description someone else wrote, waiting for the second.
    pub armed: RwSignal<bool>,

    pub mode: RwSignal<Option<Mode>>,
    pub text: RwSignal<String>,
    /// The highlighted choice, itself rather than its place; none is the first.
    pub hot: RwSignal<Option<Pick>>,
    /// The last search for people in Jira, and whom it found.
    pub found: RwSignal<(String, Vec<Person>)>,
    /// `g` was pressed.
    pub going: RwSignal<bool>,
    pub map: RwSignal<bool>,
    pub said: RwSignal<Option<Said>>,
    pub done: RwSignal<Vec<Done>>,

    /// What Space and the digits act on, as last seen.
    row_shown: StoredValue<Shown<Target>>,
    /// What a prompt offers, as last seen.
    choices_shown: StoredValue<Shown<Offered>>,
    /// The difference that `=` would write, as last seen.
    diff_shown: StoredValue<Shown<Option<Difference>>>,

    /// Text left in a prompt by Esc, by prompt and item.
    pub drafts: StoredValue<HashMap<String, String>>,
    /// A new item left half made.
    pub unfinished: StoredValue<Steps>,
    /// A prompt's text is being sent; it stays until that has worked.
    pub sending: StoredValue<bool>,
    pub sent: StoredValue<Vec<Sent>>,
    /// The rows when you asked to read the sources, and the first read with what that found.
    pub asked_news: StoredValue<Option<(Arc<Loaded>, Option<u64>)>>,
    cache: StoredValue<HashMap<String, Arc<Loaded>>>,
    cursors: StoredValue<HashMap<String, Sel>>,
    /// Where the cursor was before the filter.
    pub before_filter: StoredValue<Option<Sel>>,
    /// An item to show even if its group is folded.
    wanted: StoredValue<Option<i64>>,
    expected: StoredValue<Option<Expected>>,
    leaving: StoredValue<Option<Leaving>>,
    about: StoredValue<Option<About>>,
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
        let filters = RwSignal::new(Filters::default());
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
            filters,
            lines: Memo::new(move |_| {
                let layout = layout.get();
                view.with(|v| {
                    let Some(v) = v else { return vec![] };
                    filters.with(|f| groups::lines(&v.rows, &layout, f.of(&v.board.slug)))
                })
            }),
            sel: RwSignal::new(None),
            pane: RwSignal::new(Pane::List),
            beside: RwSignal::new(None),
            armed: RwSignal::new(false),
            mode: RwSignal::new(None),
            text: RwSignal::default(),
            hot: RwSignal::new(None),
            found: RwSignal::default(),
            going: RwSignal::new(false),
            map: RwSignal::new(false),
            said: RwSignal::new(None),
            done: RwSignal::default(),
            row_shown: StoredValue::default(),
            choices_shown: StoredValue::default(),
            diff_shown: StoredValue::default(),
            drafts: StoredValue::default(),
            unfinished: StoredValue::default(),
            sending: StoredValue::new(false),
            sent: StoredValue::new(vec![]),
            asked_news: StoredValue::new(None),
            cache: StoredValue::default(),
            cursors: StoredValue::default(),
            before_filter: StoredValue::new(None),
            wanted: StoredValue::new(None),
            expected: StoredValue::new(None),
            leaving: StoredValue::new(None),
            about: StoredValue::new(None),
            round: StoredValue::new(0),
            busy: StoredValue::new(false),
            again: StoredValue::new(false),
            navigate: StoredValue::new(Box::new(navigate)),
        };
        provide_context(app);
        app.follow_url();
        app.keep_cursor();
        app.read_detail_of_cursor();
        Effect::new(move || app.see_row(moves::target(app.row().as_deref()), false));
        Effect::new(move || app.see_choices(app.choices_as_seen(), false));
        Effect::new(move || {
            let on = app.beside.get() == Some(Beside::Diff);
            let d = app.at().filter(|_| on).and_then(|id| app.detail(id));
            let d = d.map(|d| (d.row.id, d.row.drift.clone(), d.projection.clone()));
            (app.diff_shown).update_value(|s| s.show(d, false, dom::now()));
        });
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
                let at = to.item.map(Sel::Item).filter(|_| to.slug == self.slug());
                if at.is_some()
                    && self
                        .lines
                        .with_untracked(|l| l.iter().any(|l| l.sel() == at))
                {
                    self.go(at);
                }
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
                self.set_filter(String::new());
                self.layout.update(|l| match section(&r) {
                    Section::Aside => l.aside = true,
                    _ => l.queue = true,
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
        if old.as_ref() != Some(&new) {
            self.view.set(Some(new.clone()));
        }
        self.outcomes(&new, round);
        self.stale(&new, round);
        self.tell_news(&new, round);
        self.leave_done(&new, round);
        let due = |e: &Expected| round >= e.from && new.row(e.item).is_some();
        if self.expected.with_value(|e| e.as_ref().is_some_and(due))
            && let Some(e) = self.expected.try_update_value(Option::take).flatten()
        {
            let to = Some(Sel::Item(e.item));
            if e.unfold {
                self.show(e.item);
            } else if self
                .lines
                .with_untracked(|l| l.iter().any(|l| l.sel() == to))
            {
                self.place(to);
            }
        }
    }

    /// The item just acted on keeps the cursor while any of its moves are still yours, and while
    /// a retried write is on its way.
    fn leave_done(self, new: &Loaded, round: u64) {
        let Some(l) = self.leaving.try_update_value(Option::take).flatten() else {
            return;
        };
        let row = new.row(l.item);
        let busy = l.settled && row.is_some_and(|r| moves::sending(r).next().is_some());
        let over = !busy && row.is_none_or(|r| !moves::mine(r));
        if !over {
            if busy || l.from.is_none_or(|from| round < from) {
                self.leaving.set_value(Some(l));
            }
            return;
        }
        let at = Some(Sel::Item(l.item));
        if self.sel.get_untracked() == at {
            let yours = |id| new.row(id).is_some_and(|r| moves::mine(r));
            let now = self.lines.get_untracked();
            let to = groups::next_yours(&l.lines, &now, at, yours);
            if to.is_some() {
                self.place(to);
            }
        }
    }

    /// How writes on their way to Jira ended.
    fn outcomes(self, new: &Loaded, round: u64) {
        let mut ended = vec![];
        self.sent.update_value(|all| {
            let (due, wait) = (all.drain(..)).partition(|s| {
                let row = new.row(s.item);
                round >= s.from && !row.is_some_and(|r| moves::sending(r).any(|o| o.id == s.op))
            });
            (ended, *all) = (due, wait);
        });
        for s in ended {
            let row = new.row(s.item);
            let name = row.map_or_else(|| format!("#{}", s.item), |r| r.name());
            let failed = row.and_then(|r| moves::failed(r).find(|o| o.id == s.op));
            if let Some(o) = failed {
                let mut words = format!("{name} {} refused", o.write.field());
                if matches!(s.end, End::Retried(_)) {
                    words.push_str(" again");
                }
                // On its own row the line says why already.
                if self.at_now() != Some(s.item) {
                    let why = o.error.as_deref().unwrap_or("Jira gave no reason");
                    words.push_str(&format!(": {why}"));
                }
                self.tell(Some(s.item), words, true, false);
                continue;
            }
            match s.end {
                End::Shown => {}
                End::Retried(d) => self.did(*d),
                End::Ticket => {
                    // On a local board the ticket is a link, else it is the item's key.
                    let link = |r: &Arc<Row>| {
                        let all = r.links.iter().filter(|l| l.kind == "jira");
                        all.max_by_key(|l| l.id).map(Link::short_text)
                    };
                    let key = row.and_then(|r| r.key.clone().or_else(|| link(r)));
                    let words = match key {
                        Some(key) => format!("{key} is the ticket of #{}", s.item),
                        None => format!("#{} has its ticket", s.item),
                    };
                    self.tell(Some(s.item), words, false, false);
                }
            }
        }
    }

    /// Drop the message once its item changes beyond what it tells of.
    fn stale(self, new: &Loaded, round: u64) {
        let over = self.about.try_update_value(|about| {
            let a = about.as_mut().filter(|a| round >= a.from)?;
            let row = a.item.and_then(|id| new.row(id));
            let now = row.map_or(vec![], |r| r.next.clone());
            // A write that Jira has yet to take may still change them.
            if self
                .sent
                .with_value(|all| all.iter().any(|s| Some(s.item) == a.item))
            {
                a.then = None;
                return None;
            }
            let over = a.then.as_ref().is_some_and(|then| *then != now);
            a.then = Some(now);
            over.then(|| *about = None)
        });
        if over.flatten().is_some() {
            self.said.set(None);
        }
    }

    /// What reading the sources brought, when you asked for it.
    fn tell_news(self, new: &Loaded, round: u64) {
        let due = (self.asked_news).with_value(|a| {
            let (was, from) = a.as_ref()?;
            (round >= (*from)?).then(|| was.clone())
        });
        if let Some(was) = due {
            self.asked_news.set_value(None);
            if was.board.id == new.board.id {
                self.say(news::between(&was.rows, &new.rows));
            }
        }
    }

    /// The first read that will show what is done now.
    pub fn next_round(self) -> u64 {
        self.round.get_value() + 1
    }

    // ---- what you have seen ----

    fn see_row(self, t: Target, yours: bool) {
        (self.row_shown).update_value(|s| s.show(t, yours, dom::now()));
    }

    fn see_choices(self, c: Offered, yours: bool) {
        (self.choices_shown).update_value(|s| s.show(c, yours, dom::now()));
    }

    /// What the prompt offers now. Tracks.
    fn choices_as_seen(self) -> Offered {
        let all = self.choices();
        let hot = all.get(self.hot_of(&all)).map(|c| c.pick.clone());
        let keyed = (all.into_iter()).filter(|c| !c.key.is_empty());
        (hot, keyed.map(|c| (c.key, c.pick)).collect())
    }

    /// The choices are as you made them: opened, typed or stepped through.
    pub fn chose(self) {
        self.see_choices(untrack(|| self.choices_as_seen()), true);
    }

    /// The focus moved in a redrawn panel.
    pub fn unsettle(self) {
        self.row_shown.update_value(|s| s.disturb(dom::now()));
    }

    /// Whether a key that acts on the row may, on what you have seen of it.
    pub fn ready(self) -> bool {
        let now = dom::now();
        let ready = self.row_shown.with_value(|s| s.ready(now));
        match ready {
            Ready::Yes => self.row_shown.update_value(|s| s.acted(now)),
            Ready::Unseen => dom::flash("#list .on .turn"),
            Ready::Again => {}
        }
        ready == Ready::Yes
    }

    /// The same for writing the difference: it has to have been on screen, and each press counts
    /// once.
    pub fn ready_to_write(self) -> bool {
        let now = dom::now();
        let ready = self.diff_shown.with_value(|s| s.ready(now));
        match ready {
            Ready::Yes => self.diff_shown.update_value(|s| s.acted(now)),
            Ready::Unseen => dom::flash("#side header .turn"),
            Ready::Again => {}
        }
        ready == Ready::Yes
    }

    /// The same for one that takes a choice.
    pub fn ready_to_choose(self) -> bool {
        let ready = self.choices_shown.with_value(|s| s.ready(dom::now()));
        if ready == Ready::Unseen {
            dom::flash("#line .turn");
        }
        ready == Ready::Yes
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

    /// You put it there.
    pub fn go(self, to: Option<Sel>) {
        self.leaving.set_value(None);
        self.place(to);
        self.see_row(moves::target(self.row_now().as_deref()), true);
    }

    /// Show an item wherever it is.
    fn show(self, id: i64) {
        self.want(id);
        self.leaving.set_value(None);
        self.place(Some(Sel::Item(id)));
        let lines = self.lines.get_untracked();
        self.settle(&lines, &lines);
    }

    /// If its group is folded, unfold it.
    pub fn want(self, id: i64) {
        self.wanted.set_value(Some(id));
    }

    /// The cursor goes to this item once it is read again.
    pub fn expect(self, item: i64, unfold: bool) {
        let from = self.next_round();
        self.expected
            .set_value(Some(Expected { item, from, unfold }));
    }

    /// You are acting on this item: once that is over, on to the next.
    /// `settled` waits for Jira's answer first.
    pub fn leave_after(self, item: i64, settled: bool) {
        if self.at_now() == Some(item) {
            self.leaving.set_value(Some(Leaving {
                item,
                lines: self.lines.get_untracked(),
                from: None,
                settled,
            }));
        }
    }

    /// The act is in; the next read shows it. Refused, the cursor stays.
    pub fn acted(self, item: i64, done: bool) {
        let from = self.next_round();
        self.leaving.update_value(|leaving| {
            if let Some(l) = leaving.as_mut().filter(|l| l.item == item) {
                l.from = Some(from);
                if !done {
                    *leaving = None;
                }
            }
        });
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

    pub fn applies_now(self, act: Act) -> bool {
        untrack(|| self.applies(keys::of(act).applies))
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
                local: v.as_ref().is_some_and(|v| !v.board.sources.synced()),
                jira: v.as_ref().and_then(|v| v.board.sources.jira.as_ref()),
                undo,
            })
        })
    }

    /// The filter of the board on screen. Tracks.
    pub fn filter(self) -> String {
        let slug = self.place.with(|p| p.slug.clone());
        self.filters.with(|f| f.of(&slug).to_string())
    }

    pub fn set_filter(self, text: String) {
        let slug = self.slug();
        if self.filters.with_untracked(|f| f.of(&slug) != text) {
            self.filters.update(|f| f.set(&slug, text));
        }
    }

    /// The filter hides everything, so no key has an item to act on. Tracks.
    pub fn no_match(self) -> bool {
        self.lines.with(Vec::is_empty) && !self.filter().trim().is_empty()
    }

    /// The next board that has something held up by you. Tracks.
    pub fn next_board(self) -> Option<BoardSummary> {
        let here = self.place.with(|p| p.slug.clone());
        self.boards.with(|all| {
            let i = all.iter().position(|b| b.board.slug == here)?;
            let mut others = all[i + 1..].iter().chain(&all[..i]);
            others.find(|b| b.pressing > 0).cloned()
        })
    }

    /// Whether anything on this board is yours. Tracks.
    pub fn some_yours(self) -> bool {
        (self.view).with(|v| {
            v.as_ref()
                .is_some_and(|v| v.rows.iter().any(|r| moves::mine(r)))
        })
    }

    // ---- the line ----

    /// `item` is what it is about; `undo` says that `z` takes it back.
    pub fn tell(self, item: Option<i64>, words: String, bad: bool, undo: bool) {
        let from = self.next_round();
        self.about.set_value(Some(About {
            item,
            from,
            then: None,
        }));
        self.said.set(Some(Said { words, bad, undo }));
    }

    /// Something about the row as it is now.
    fn remark(self, words: String, bad: bool) {
        let row = self.row_now();
        self.about.set_value(Some(About {
            item: self.at_now(),
            from: 0,
            then: Some(row.map_or(vec![], |r| r.next.clone())),
        }));
        let undo = false;
        self.said.set(Some(Said { words, bad, undo }));
    }

    pub fn say(self, words: impl Into<String>) {
        self.remark(words.into(), false);
    }

    pub fn complain(self, words: impl Into<String>) {
        self.remark(words.into(), true);
    }

    /// A write that went wrong; the read after it may show why.
    pub fn refused(self, item: i64, words: String) {
        self.tell(Some(item), words, true, false);
    }

    pub fn did(self, d: Done) {
        self.tell(Some(d.item), d.words.clone(), false, d.back.possible());
        self.done.update(|all| all.push(d));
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
