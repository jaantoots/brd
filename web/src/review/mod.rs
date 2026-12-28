//! Reviewing the code of an item's PRs: what is open, how far you are, and what the keys do.
//! `page` draws it.

mod code;
mod keys;
mod page;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use brd_model::review::*;
use brd_model::{PrId, Row, RowPr};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::app::{App, Place, storage};
use crate::icons;
use crate::mode::{Mode, Pick, To};
use crate::undo::{Back, Note};
use crate::{api, dom, marks};
use code::Chosen;
pub use keys::{BOARD, Do, find};
pub use page::{Page, focus};

const HIDE: &str = "brd.review.all";

/// Where you are: a file, and a hunk of it or its head.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct At {
    pub file: usize,
    pub hunk: Option<usize>,
}

type Marks = Arc<HashSet<String>>;

/// Of a file, on one side, from and to; all of it without them.
type Range = (FileDiff, Side, Option<(u32, u32)>);

#[derive(Clone, Copy)]
pub struct Review {
    /// The PRs read so far, by key.
    opened: RwSignal<HashMap<String, Arc<Opened>>>,
    marks: RwSignal<HashMap<String, Marks>>,
    /// Being read, and what went wrong.
    reading: RwSignal<HashSet<String>>,
    failed: RwSignal<HashMap<String, String>>,
    undo: StoredValue<HashMap<String, Vec<Marking>>>,
    /// What is said on each, and the change of the PR it is as of.
    talks: RwSignal<HashMap<String, Arc<Talk>>>,
    heard: StoredValue<HashMap<String, String>>,
    /// The thread that keys act on.
    thread: RwSignal<Option<String>>,
    /// Whether the description and conversation show, once you have said so.
    about: RwSignal<Option<bool>>,
    /// Where you were in each.
    places: StoredValue<HashMap<String, At>>,

    pub filter: RwSignal<String>,
    /// Keep what is reviewed out of the way.
    hide: RwSignal<bool>,
    at: RwSignal<At>,
    chosen: RwSignal<Option<Chosen>>,
    /// Files you folded or unfolded yourself, by path.
    folds: RwSignal<HashMap<String, bool>>,
    /// The file shown though reviewed, until you go to another.
    kept: RwSignal<Option<String>>,
    /// Hunks shown whole though reviewed, and lines shown of the gaps, from above and from below.
    whole: RwSignal<HashSet<(String, usize)>>,
    gaps: RwSignal<HashMap<(String, usize), (u32, u32)>>,
    /// Files in full, by blob.
    texts: RwSignal<HashMap<String, Arc<Text>>>,
    /// Marks to save, in the order made.
    unsaved: StoredValue<Vec<(PrId, Marking)>>,
    /// How many were made.
    made: StoredValue<u64>,
    saving: StoredValue<bool>,
}

impl Default for Review {
    fn default() -> Self {
        let all = storage().and_then(|s| s.get_item(HIDE).ok().flatten());
        Self {
            opened: RwSignal::default(),
            marks: RwSignal::default(),
            reading: RwSignal::default(),
            failed: RwSignal::default(),
            undo: StoredValue::default(),
            talks: RwSignal::default(),
            heard: StoredValue::default(),
            thread: RwSignal::default(),
            about: RwSignal::default(),
            places: StoredValue::default(),
            filter: RwSignal::default(),
            hide: RwSignal::new(all.is_none()),
            at: RwSignal::default(),
            chosen: RwSignal::default(),
            folds: RwSignal::default(),
            kept: RwSignal::default(),
            whole: RwSignal::default(),
            gaps: RwSignal::default(),
            texts: RwSignal::default(),
            unsaved: StoredValue::default(),
            made: StoredValue::default(),
            saving: StoredValue::default(),
        }
    }
}

/// The PRs of an item that can be reviewed, in the order they are listed.
pub fn prs(r: &Row) -> Vec<&RowPr> {
    marks::stacks(r).into_iter().flatten().flatten().collect()
}

/// Which to open first: one with code you haven't reviewed.
fn first(r: &Row) -> Option<PrId> {
    let all = prs(r);
    let left = |p: &&&RowPr| p.progress.as_ref().is_none_or(|p| !p.done());
    let to = (all.iter().find(left).or(all.first())).map(|p| p.pr.id());
    to.or_else(|| marks::past(r).first().map(|p| p.pr.id()))
}

/// Nobody reads a file this long, or one a tool wrote, without asking for it.
const LONG: u32 = 1500;

impl App {
    /// The PR under review. Tracks.
    pub fn pr(self) -> Option<PrId> {
        self.place.with(|p| p.pr.clone())
    }

    pub fn start_review(self, r: &Row) {
        if let Some(pr) = first(r) {
            self.review_pr(r.id, pr);
        }
    }

    pub fn review_place(self, item: i64, pr: PrId) -> Place {
        Place {
            slug: self.slug(),
            item: Some(item),
            pr: Some(pr),
        }
    }

    fn review_pr(self, item: i64, pr: PrId) {
        // Going from one to another is one step back to the item.
        let within = self.place.with_untracked(|p| p.pr.is_some());
        self.navigate(&self.review_place(item, pr), within);
    }

    /// Follow the URL from one PR to the next.
    pub fn follow_review(self) {
        let rv = self.review;
        let pr = Memo::new(move |_| self.pr());
        Effect::new(move |before: Option<Option<PrId>>| {
            let now = pr.get();
            if let Some(Some(was)) = &before {
                let at = rv.at.get_untracked();
                rv.places.update_value(|all| _ = all.insert(was.key(), at));
            }
            rv.chosen.set(None);
            rv.thread.set(None);
            rv.about.set(None);
            rv.filter.set(String::new());
            rv.folds.update(HashMap::clear);
            rv.kept.set(None);
            rv.whole.update(HashSet::clear);
            rv.gaps.update(HashMap::clear);
            if let Some(id) = &now {
                self.arrive(id.clone());
                self.find_item(id.clone());
            }
            now
        });
        // The keys act on what is on screen.
        Effect::new(move |before: Option<String>| {
            let filter = rv.filter.get();
            let other = before.is_some_and(|b| b != filter);
            if other
                && let Some(id) = rv.thread.get_untracked()
                && let Some(s) = self.sheet_now()
                && !(s.shown().iter())
                    .flat_map(|i| s.threads_of(&s.opened.files[*i]))
                    .any(|t| t.id == id)
            {
                rv.thread.set(None);
            }
            if other
                && let Some(s) = self.sheet_now()
                && !s.shown().contains(&rv.at.get_untracked().file)
                && let Some(to) = s.stops(false).first()
            {
                self.go_to(*to);
            }
            filter
        });
        // Something was said, resolved or pushed: the sync tells when a PR last changed. It doesn't
        // read one that is on no board, nor tell of each check, so those are asked for by the minute.
        let minute = Memo::new(move |_| (self.now.get() / 60_000.0).floor());
        let running = Memo::new(move |_| {
            let key = pr.get()?.key();
            let on = |t: &Arc<Talk>| t.checks.iter().any(|c| c.state == CheckState::Running);
            rv.talks.with(|all| all.get(&key).map(on))
        });
        let changed = Memo::new(move |_| {
            let id = pr.get()?;
            let row = self.review_row();
            let p = row
                .as_ref()
                .and_then(|r| r.prs.iter().find(|p| p.pr.id() == id));
            let at = p.map(|p| format!("{} {:?}", p.pr.updated_at, p.pr.ci));
            let by_minute = p.is_none() || running.get() == Some(true);
            let minute = by_minute.then(|| minute.get());
            Some((id, format!("{at:?} {minute:?}")))
        });
        Effect::new(move || {
            let Some((id, at)) = changed.get() else {
                return;
            };
            let known = rv.heard.with_value(|h| h.get(&id.key()) == Some(&at));
            if !known {
                self.listen(id, at);
            }
        });
    }

    /// With only a PR in the URL: the item it is part of, for the others beside it.
    fn find_item(self, id: PrId) {
        if self.opened().is_some() {
            return;
        }
        spawn_local(async move {
            let Ok(Some((slug, item))) = api::item_of(&id).await else {
                return;
            };
            let at = self.place.get_untracked();
            if at.pr.as_ref() == Some(&id) && at.item.is_none() {
                let item = Some(item);
                self.navigate(&Place { slug, item, ..at }, true);
            }
        });
    }

    pub fn review_any(self, text: &str) {
        let org = self.view.with_untracked(|v| {
            let sources = &v.as_ref()?.board.sources;
            Some(sources.github.as_ref()?.org.clone())
        });
        let Some(pr) = PrId::parse(text, org.as_deref()) else {
            return self.complain("a PR's URL, owner/repo#n or repo#n");
        };
        self.finish();
        let to = Place {
            slug: self.slug(),
            item: None,
            pr: Some(pr),
        };
        self.navigate(&to, false);
    }

    /// The item whose PRs are reviewed, if it is one's. The list's cursor can be on another. Tracks.
    pub fn review_row(self) -> Option<Arc<Row>> {
        self.row_of(self.place.with(|p| p.item)?)
    }

    fn listen(self, id: PrId, at: String) {
        let rv = self.review;
        spawn_local(async move {
            match api::talk(&id).await {
                Ok(t) => {
                    rv.heard.update_value(|h| _ = h.insert(id.key(), at));
                    self.heard(&id, t);
                }
                Err(e) => self.complain(e.to_string()),
            }
        });
    }

    fn heard(self, id: &PrId, t: Talk) {
        let same = |all: &HashMap<_, Arc<Talk>>| all.get(&id.key()).is_some_and(|old| **old == t);
        if !self.review.talks.with_untracked(same) {
            (self.review.talks).update(|all| _ = all.insert(id.key(), Arc::new(t)));
        }
    }

    fn arrive(self, id: PrId) {
        let rv = self.review;
        let was = rv.places.with_value(|all| all.get(&id.key()).copied());
        rv.at.set(was.unwrap_or_default());
        if rv.opened.with_untracked(|all| all.contains_key(&id.key())) {
            self.show_place(was);
        }
        // Again even if it is here: it can have been read ahead, or pushed to.
        self.read(id, true);
    }

    /// Put the cursor where you were, or on the first hunk that is left.
    fn show_place(self, was: Option<At>) {
        let Some(sheet) = self.sheet_now() else {
            return;
        };
        let fits = |at: &At| {
            let f = sheet.opened.files.get(at.file);
            f.is_some_and(|f| at.hunk.is_none_or(|h| h < f.hunks.len()))
        };
        let to = was.filter(fits).or_else(|| {
            sheet
                .stops(true)
                .into_iter()
                .next()
                .or_else(|| sheet.stops(false).into_iter().next())
        });
        // With the PR's title, when there is nothing to pass by.
        let first = to.is_none() || to.as_ref() == sheet.stops(false).first();
        self.review.at.set(to.unwrap_or_default());
        page::scroll_to(to.filter(|_| !first));
    }

    /// Read a PR. `looking`: it is on screen, rather than read ahead.
    fn read(self, id: PrId, looking: bool) {
        let rv = self.review;
        let key = id.key();
        if !rv
            .reading
            .try_update(|r| r.insert(key.clone()))
            .unwrap_or(false)
        {
            return;
        }
        spawn_local(async move {
            // What was marked just now is in the answer only once it is saved.
            self.saved().await;
            let made = rv.made.get_value();
            let got = api::open_pr(&id, looking).await;
            rv.reading.update(|r| _ = r.remove(&key));
            let here = || self.place.with_untracked(|p| p.pr.as_ref() == Some(&id));
            match got {
                Ok(o) => {
                    rv.failed.update(|f| _ = f.remove(&key));
                    self.take(&key, o, here(), made == rv.made.get_value());
                    if looking && here() {
                        self.read_ahead(&id);
                    }
                }
                Err(e) if looking => rv.failed.update(|f| _ = f.insert(key, e.to_string())),
                Err(_) => {}
            }
            // It was read ahead when you came to it.
            if !looking && here() {
                self.read(id, true);
            }
        });
    }

    /// `whole`: nothing was marked while it was read.
    fn take(self, key: &str, o: Opened, here: bool, whole: bool) {
        let rv = self.review;
        let old = rv.opened.with_untracked(|all| all.get(key).cloned());
        if whole || old.is_none() {
            let marks: HashSet<String> = o.reviewed.iter().cloned().collect();
            let same = (rv.marks).with_untracked(|m| m.get(key).is_some_and(|m| **m == marks));
            if !same {
                rv.marks
                    .update(|m| _ = m.insert(key.into(), Arc::new(marks)));
            }
        }
        let same = old.as_ref().is_some_and(|old| old.files == o.files);
        if same
            && old
                .as_ref()
                .is_some_and(|old| old.pr == o.pr && old.before == o.before)
        {
            return;
        }
        // The cursor stays on its file, as the list of them can be another.
        let at = rv.at.get_untracked();
        let path = (old.as_ref()).and_then(|old| Some(old.files.get(at.file)?.path.clone()));
        let file = path.and_then(|p| o.files.iter().position(|f| f.path == p));
        let new = Arc::new(o);
        rv.opened.update(|all| _ = all.insert(key.into(), new));
        if here && !same {
            rv.chosen.set(None);
            let was = file.map(|file| At { file, hunk: None });
            self.show_place(was.filter(|_| old.is_some()));
        }
    }

    /// The PRs on either side, so that going there takes no time.
    fn read_ahead(self, id: &PrId) {
        for by in [1, -1] {
            if let Some(next) = self.beside_pr(id, by)
                && !(self.review.opened).with_untracked(|all| all.contains_key(&next.key()))
            {
                self.read(next, false);
            }
        }
    }

    fn beside_pr(self, id: &PrId, by: isize) -> Option<PrId> {
        let row = untrack(|| self.review_row())?;
        let all = prs(&row);
        let at = all.iter().position(|p| p.pr.id() == *id)?;
        Some(all.get(at.checked_add_signed(by)?)?.pr.id())
    }

    /// The open PR with your marks. Tracks.
    pub fn sheet(self) -> Option<Sheet> {
        let key = self.pr()?.key();
        let rv = self.review;
        Some(Sheet {
            opened: rv.opened.with(|all| all.get(&key).cloned())?,
            marks: rv.marks.with(|all| all.get(&key).cloned())?,
            filter: rv.filter.get(),
            hide: rv.hide.get(),
            talk: rv.talks.with(|all| all.get(&key).cloned()),
            folds: rv.folds.get(),
            kept: rv.kept.get(),
        })
    }

    fn sheet_now(self) -> Option<Sheet> {
        untrack(|| self.sheet())
    }

    // ---- what the keys do ----

    pub fn press_review(self, key: &str, held: bool) -> bool {
        let Some(k) = find(key) else { return false };
        if !held || k.act.repeats() {
            self.review_do(k.act);
        }
        true
    }

    pub fn review_do(self, act: Do) {
        let rv = self.review;
        let Some(id) = untrack(|| self.pr()) else {
            return;
        };
        self.said.set(None);
        match act {
            Do::Back => return self.leave_review(),
            Do::Keys => return self.map.update(|m| *m = !*m),
            Do::Refresh => {
                self.listen(id.clone(), String::new());
                return self.read(id, true);
            }
            Do::About => {
                let on = untrack(|| self.about_shown());
                rv.about.set(Some(!on));
                return page::scroll_to(None);
            }
            Do::CommentPr => return self.ask_there(To::Pr),
            Do::AnyPr => return self.ask(Mode::AnyPr),
            Do::Failed => {
                let talk = rv.talks.with_untracked(|t| t.get(&id.key()).cloned());
                let failed = talk.map_or(vec![], |t| failed(&t));
                return match &failed[..] {
                    [] => self.say("no check failed"),
                    [one] => dom::open_url(&one.url),
                    _ => self.ask(Mode::Checks(failed)),
                };
            }
            Do::Browse => {
                return dom::open_url(&format!(
                    "https://github.com/{}/{}/pull/{}",
                    id.owner, id.repo, id.number
                ));
            }
            Do::Up | Do::Down => {
                let by = if act == Do::Up { 1 } else { -1 };
                return match (self.beside_pr(&id, by), self.opened()) {
                    (Some(pr), Some(item)) => self.review_pr(item, pr),
                    _ => self.say(if by > 0 {
                        "the last PR"
                    } else {
                        "the first PR"
                    }),
                };
            }
            _ => {}
        }
        let Some(s) = self.sheet_now() else { return };
        let at = rv.at.get_untracked();
        match act {
            Do::Next => self.step_to(&s.stops(false), at, true),
            Do::Prev => self.step_to(&s.stops(false), at, false),
            Do::NextFile | Do::PrevFile => {
                if let Some(file) = s.beside_file(at, act == Do::NextFile) {
                    self.open_file(file);
                }
            }
            Do::NextLeft | Do::PrevLeft => self.next_left(&s, at, act == Do::NextLeft),
            Do::Toggle | Do::ToggleFile
                if rv.chosen.get_untracked().is_none() && !s.shown().contains(&at.file) =>
            {
                self.say("no file here");
            }
            Do::Toggle => self.toggle_here(&s, at),
            Do::ToggleFile => {
                if let Some(f) = s.opened.files.get(at.file) {
                    let on = self.toggle(f.ids().map(String::from).collect());
                    if on == Some(true) {
                        self.after(at.file, None);
                    }
                }
            }
            Do::ToggleAll => match self.toggle(s.listed_ids()) {
                Some(true) => {
                    rv.kept.set(None);
                    self.say("marked as reviewed; u takes it back");
                }
                Some(false) => {
                    let first = self
                        .sheet_now()
                        .and_then(|s| s.stops(true).first().copied());
                    self.go_to(first.unwrap_or(at));
                    self.say("no longer reviewed; u takes it back");
                }
                None => self.say("no files here"),
            },
            Do::Undo => match rv
                .undo
                .try_update_value(|u| u.get_mut(&id.key())?.pop())
                .flatten()
            {
                Some(m) => self.mark_lines(id, Marking { on: !m.on, ..m }),
                None => self.say("nothing to undo"),
            },
            Do::Hide => {
                rv.hide.update(|h| *h = !*h);
                rv.kept.set(None);
                rv.whole.update(HashSet::clear);
                if let Some(st) = storage() {
                    let _ = match rv.hide.get_untracked() {
                        true => st.remove_item(HIDE),
                        false => st.set_item(HIDE, "1"),
                    };
                }
                self.go_to(at);
            }
            Do::Fold => {
                self.fold_file(at.file);
                self.go_to(At { hunk: None, ..at });
            }
            Do::Filter => {
                self.ask(Mode::Files);
                self.text.set(rv.filter.get_untracked());
            }
            Do::NextThread | Do::PrevThread => self.next_thread(&s, act == Do::NextThread),
            Do::Answer | Do::Resolve => match self.thread_here(&s, at) {
                Some(t) if act == Do::Answer => self.ask_there(To::Thread(t.id.clone(), gist(&t))),
                Some(t) => self.ask_there(To::Resolve(t.id.clone(), !t.resolved, gist(&t))),
                None => self.say("choose a thread"),
            },
            Do::Comment => match self.lines_to_say(&s) {
                Ok(lines) => {
                    let pending = s.talk.as_ref().and_then(|t| t.pending);
                    self.ask_there(To::Lines(lines, pending));
                }
                Err(why) => self.say(why),
            },
            Do::Verdict => match &s.talk {
                Some(t) => self.ask_there(To::Verdict {
                    head: s.opened.pr.head_sha.clone(),
                    mine: t.mine,
                    pending: t.pending,
                }),
                None => self.say("still reading"),
            },
            Do::Editor => self.open_editor(&s, at),
            Do::CopyRef | Do::CopyLink | Do::CopyCode => self.copy_lines(act, &s, at),
            _ => {}
        }
    }

    /// The choice of lines, the thread, a reviewed file, the filter, the map, then the page.
    fn leave_review(self) {
        let rv = self.review;
        if rv.chosen.get_untracked().is_some() {
            rv.chosen.set(None);
        } else if rv.thread.get_untracked().is_some() {
            rv.thread.set(None);
        } else if rv.kept.with_untracked(Option::is_some) {
            rv.kept.set(None);
        } else if !rv.filter.with_untracked(String::is_empty) {
            rv.filter.set(String::new());
        } else if self.map.get_untracked() {
            self.map.set(false);
        } else {
            let at = self.place.get_untracked();
            self.navigate(&Place { pr: None, ..at }, false);
        }
    }

    pub fn go_to(self, at: At) {
        self.review.thread.set(None);
        self.put_away(at.file);
        self.review.at.set(at);
        page::scroll_to(Some(at));
    }

    /// The reviewed file that was open, on the way to another.
    fn put_away(self, to: usize) {
        let kept = self.review.kept;
        let path = (self.sheet_now()).and_then(|s| Some(s.opened.files.get(to)?.path.clone()));
        if kept.with_untracked(|k| k.is_some() && *k != path) {
            kept.set(None);
        }
    }

    fn step_to(self, stops: &[At], at: At, down: bool) {
        let to = match down {
            true => stops.iter().find(|s| **s > at).or(stops.last()),
            false => stops.iter().rev().find(|s| **s < at).or(stops.first()),
        };
        if let Some(to) = to {
            self.go_to(*to);
        }
    }

    /// Goes round, so that nothing that is left is missed.
    fn next_left(self, s: &Sheet, at: At, down: bool) {
        let left = s.stops(true);
        let to = match down {
            true => left.iter().find(|s| **s > at).or(left.first()),
            false => left.iter().rev().find(|s| **s < at).or(left.last()),
        };
        match to {
            Some(to) => self.go_to(*to),
            None => self.say("all reviewed"),
        }
    }

    /// On from what was just reviewed, to what is left.
    fn after(self, file: usize, hunk: Option<usize>) {
        if let Some(s) = self.sheet_now() {
            if s.opened.files.get(file).is_some_and(|f| s.left(f) == 0) {
                self.review.kept.set(None);
            }
            let hunk = hunk.or(Some(usize::MAX));
            self.next_left(&s, At { file, hunk }, true);
        }
    }

    fn toggle_here(self, s: &Sheet, at: At) {
        let Some(f) = s.opened.files.get(at.file) else {
            return;
        };
        if let Some(c) = self.review.chosen.get_untracked() {
            let of = s.opened.files.iter().find(|f| f.path == c.path);
            let ids: Vec<String> = (of.iter().flat_map(|f| &f.hunks))
                .flat_map(|h| h.lines.iter().zip(c.covers(h)))
                .filter(|(l, on)| *on && !l.id.is_empty())
                .map(|(l, _)| l.id.clone())
                .collect();
            if ids.is_empty() {
                return self.say("no changed lines among these");
            }
            self.toggle(ids);
            return self.review.chosen.set(None);
        }
        // On a file's head: what of it is left first.
        let left = |h: &Hunk| h.ids().any(|i| !s.marks.contains(i));
        let hunk = at.hunk.or_else(|| f.hunks.iter().position(left));
        // What is folded is seen before it is marked.
        if hunk.is_some() && s.folded(f) {
            self.fold_file(at.file);
            return self.go_to(At { hunk, ..at });
        }
        let ids: Vec<String> = match hunk.and_then(|h| f.hunks.get(h)) {
            Some(h) => h.ids().map(String::from).collect(),
            None => f.ids().map(String::from).collect(),
        };
        if self.toggle(ids) == Some(true) {
            self.after(at.file, hunk);
        }
    }

    /// Mark lines, or unmark them when all are. Says which.
    pub fn toggle(self, ids: Vec<String>) -> Option<bool> {
        let id = untrack(|| self.pr())?;
        let marks = (self.review.marks).with_untracked(|m| m.get(&id.key()).cloned())?;
        let on = ids.iter().any(|i| !marks.contains(i));
        let ids: Vec<String> = (ids.into_iter())
            .filter(|i| marks.contains(i) != on)
            .collect();
        if ids.is_empty() {
            return None;
        }
        let m = Marking { ids, on };
        self.review.undo.update_value(|u| {
            u.entry(id.key()).or_default().push(m.clone());
        });
        self.mark_lines(id, m);
        Some(on)
    }

    fn show_marks(self, id: &PrId, m: &Marking) {
        self.review.marks.update(|all| {
            let marks = Arc::make_mut(all.entry(id.key()).or_default());
            for i in &m.ids {
                if m.on {
                    marks.insert(i.clone());
                } else {
                    marks.remove(i);
                }
            }
        });
    }

    fn mark_lines(self, id: PrId, m: Marking) {
        let rv = self.review;
        self.show_marks(&id, &m);
        rv.made.update_value(|n| *n += 1);
        rv.unsaved.update_value(|u| u.push((id, m)));
        spawn_local(self.saved());
    }

    /// Send what is marked, one after another. Done once nothing is left to send.
    async fn saved(self) {
        let rv = self.review;
        if rv.saving.get_value() {
            while rv.saving.get_value() {
                gloo_timers::future::TimeoutFuture::new(20).await;
            }
            return;
        }
        rv.saving.set_value(true);
        while let Some((id, m)) = rv.unsaved.with_value(|u| u.first().cloned()) {
            match api::mark_lines(&id, &m).await {
                Ok(()) => rv.unsaved.update_value(|u| _ = u.remove(0)),
                // They wait for it: brd is being restarted, say.
                Err(e) if e.unreachable() => {
                    self.complain(format!("not saved yet: {e}"));
                    gloo_timers::future::TimeoutFuture::new(2000).await;
                }
                Err(e) => {
                    self.unmark(&id);
                    self.complain(format!("not marked: {e}"));
                }
            }
        }
        rv.saving.set_value(false);
    }

    /// Take back what wasn't saved of a PR, the last first.
    fn unmark(self, id: &PrId) {
        let rv = self.review;
        let mut refused = vec![];
        rv.unsaved.update_value(|u| {
            let (theirs, rest) = u.drain(..).partition(|(of, _)| of == id);
            (refused, *u) = (theirs, rest);
        });
        rv.undo.update_value(|u| _ = u.remove(&id.key()));
        for (_, m) in refused.iter().rev() {
            self.show_marks(
                id,
                &Marking {
                    on: !m.on,
                    ..m.clone()
                },
            );
        }
    }

    pub fn fold_file(self, file: usize) {
        let Some(s) = self.sheet_now() else { return };
        if let Some(f) = s.opened.files.get(file) {
            let to = !s.folded(f);
            (self.review.folds).update(|all| _ = all.insert(f.path.clone(), to));
        }
    }

    /// Go to a file from the list of them, also one that is out of the way.
    pub fn open_file(self, file: usize) {
        let Some(s) = self.sheet_now() else { return };
        let Some(f) = s.opened.files.get(file) else {
            return;
        };
        if s.hide && s.left(f) == 0 {
            self.review.kept.set(Some(f.path.clone()));
        }
        self.go_to(At { file, hunk: None });
    }

    // ---- what is said ----

    /// Until you have begun, what the PR is about comes first. Tracks.
    pub fn about_shown(self) -> bool {
        let begun = || {
            let s = self.sheet()?;
            Some(
                s.opened
                    .files
                    .iter()
                    .flat_map(|f| f.ids())
                    .any(|i| s.marks.contains(i)),
            )
        };
        (self.review.about.get()).unwrap_or_else(|| !begun().unwrap_or(false))
    }

    fn ask_there(self, to: To) {
        if let Some(pr) = untrack(|| self.pr()) {
            let item = self.opened().unwrap_or_default();
            self.ask(Mode::Say(item, pr, to));
        }
    }

    /// The thread under the cursor, else the only open one of the hunk.
    fn thread_here(self, s: &Sheet, at: At) -> Option<Thread> {
        let threads = &s.talk.as_ref()?.threads;
        if let Some(id) = self.review.thread.get_untracked() {
            return threads.iter().find(|t| t.id == id).cloned();
        }
        let f = s.opened.files.get(at.file)?;
        let h = f.hunks.get(at.hunk?)?;
        if !s.shown().contains(&at.file) {
            return None;
        }
        let mut open = s.open_on(f, h);
        open.next().filter(|_| open.next().is_none()).cloned()
    }

    fn next_thread(self, s: &Sheet, down: bool) {
        let open = s.open_threads();
        let now = self.review.thread.get_untracked();
        let i = now.and_then(|id| open.iter().position(|(_, t)| t.id == id));
        let to = match (i, open.len()) {
            (_, 0) => return self.say("no open threads"),
            (Some(i), n) if down => (i + 1) % n,
            (Some(i), n) => (i + n - 1) % n,
            // From the cursor on.
            (None, _) => {
                let at = self.review.at.get_untracked();
                let after = open.iter().position(|(a, _)| *a >= at);
                after.unwrap_or(0)
            }
        };
        let (at, t) = &open[to];
        let path = t.path.clone();
        self.review.folds.update(|f| _ = f.insert(path, false));
        self.review.thread.set(Some(t.id.clone()));
        self.put_away(at.file);
        self.review.at.set(*at);
        page::scroll_to_thread(*at, t.id.clone());
    }

    /// GitHub takes a comment only on lines of the diff.
    fn lines_to_say(self, s: &Sheet) -> Result<Lines, &'static str> {
        let c = (self.review.chosen.get_untracked()).ok_or("choose lines")?;
        let f = s.opened.files.iter().find(|f| f.path == c.path);
        let on = |n: u32| {
            let mut lines = f.iter().flat_map(|f| &f.hunks).flat_map(|h| &h.lines);
            lines.any(|l| code::is_at(l, c.side, n))
        };
        if !on(c.from) || !on(c.to) {
            return Err("GitHub takes comments only on lines of the diff");
        }
        Ok(Lines {
            path: c.path,
            side: c.side,
            from: c.from,
            to: c.to,
            head: s.opened.pr.head_sha.clone(),
        })
    }

    /// Enter in a prompt whose words go to GitHub. They stay in it until they are there.
    pub fn say_there(self, item: i64, pr: PrId, to: To, pick: Option<Pick>, body: String) {
        let bare = |v| v == Verdict::Approve;
        let (what, note) = match (to, pick) {
            (To::Resolve(thread, on, _), _) => {
                let (icon, says) = match on {
                    true => (icons::PASS, "resolved"),
                    false => (icons::UNDO, "opened again"),
                };
                (Say::Resolve { thread, on }, Note::new(icon, says, ""))
            }
            (To::Verdict { head, pending, .. }, Some(Pick::Verdict(verdict))) => {
                if body.is_empty() && pending.is_none() && !bare(verdict) {
                    return;
                }
                let note = Note::new(icons::REVIEW_PR, "reviewed", verdict.words());
                let say = Say::Submit {
                    verdict,
                    body,
                    head,
                };
                (say, note)
            }
            _ if body.is_empty() => return,
            (To::Lines(at, _), Some(Pick::InReview(in_review))) => {
                let says = if in_review {
                    "added to your review"
                } else {
                    "commented"
                };
                let say = Say::Lines {
                    at,
                    body,
                    in_review,
                };
                (say, Note::new(icons::THREAD, says, ""))
            }
            (To::Pr, _) => (
                Say::Comment { body },
                Note::new(icons::THREAD, "commented", ""),
            ),
            (To::Thread(thread, _), _) => {
                let note = Note::new(icons::ANSWER, "answered", "");
                (Say::Reply { thread, body }, note)
            }
            _ => return,
        };
        let note = note.on(pr.short());
        self.send(item, note, async move {
            match api::say(&pr, &what).await? {
                Some(t) => self.heard(&pr, t),
                None => self.listen(pr, String::new()),
            }
            if matches!(what, Say::Lines { .. }) {
                self.review.chosen.set(None);
            }
            Ok(Back::No("it is on GitHub; change it there"))
        });
    }

    // ---- lines as text ----

    /// The lines chosen, else those the hunk changes, else the file.
    fn lines_at(self, s: &Sheet, at: At) -> Option<Range> {
        if let Some(c) = self.review.chosen.get_untracked() {
            let f = s.opened.files.iter().find(|f| f.path == c.path)?;
            return Some((f.clone(), c.side, Some((c.from, c.to))));
        }
        let f = s.opened.files.get(at.file)?;
        let Some(h) = at.hunk.and_then(|h| f.hunks.get(h)) else {
            let gone = f.status == FileStatus::Deleted;
            return Some((f.clone(), if gone { Side::Old } else { Side::New }, None));
        };
        let range = |of: fn(&DiffLine) -> Option<u32>| {
            let all: Vec<u32> = (h.lines.iter())
                .filter(|l| l.kind != Kind::Context)
                .filter_map(of)
                .collect();
            Some((*all.first()?, *all.last()?))
        };
        match range(|l| l.new) {
            Some(r) => Some((f.clone(), Side::New, Some(r))),
            None => Some((f.clone(), Side::Old, range(|l| l.old))),
        }
    }

    fn copy_lines(self, act: Do, s: &Sheet, at: At) {
        let Some((f, side, lines)) = self.lines_at(s, at) else {
            return;
        };
        let (path, rev, sha) = match side {
            Side::Old => (
                f.old_path.clone().unwrap_or(f.path.clone()),
                &s.opened.merge_base,
                &f.old_sha,
            ),
            Side::New => (f.path.clone(), &s.opened.pr.head_sha, &f.new_sha),
        };
        let range = |mark: &str, to: &str| match lines {
            None => String::new(),
            Some((a, b)) if a == b => format!("{mark}{a}"),
            Some((a, b)) => format!("{mark}{a}{to}{b}"),
        };
        match (act, sha, lines) {
            (Do::CopyRef, ..) => self.copy(format!("{path}{}", range(":", "-"))),
            (Do::CopyLink, ..) => {
                let pr = &s.opened.pr;
                let path: Vec<String> = path.split('/').map(api::enc).collect();
                self.copy(format!(
                    "https://github.com/{}/{}/blob/{rev}/{}{}",
                    pr.owner,
                    pr.repo,
                    path.join("/"),
                    range("#L", "-L")
                ));
            }
            (_, Some(sha), Some((a, b))) => {
                let text = self.review.texts.with_untracked(|t| t.get(sha).cloned());
                let Some(text) = text else {
                    // The old side isn't read for a file that only gained lines.
                    let on = |l: &&DiffLine| (a..=b).any(|n| code::is_at(l, side, n));
                    let lines = f.hunks.iter().flat_map(|h| &h.lines).filter(on);
                    let all: Vec<&str> = lines.map(|l| l.text.as_str()).collect();
                    return match all.len() == (b + 1 - a) as usize {
                        true => self.copy(all.join("\n")),
                        false => self.say("the file isn't here yet"),
                    };
                };
                let all: Vec<String> = (text.iter().skip(a as usize - 1))
                    .take((b + 1 - a) as usize)
                    .map(|l| l.iter().map(|(_, s)| s.as_str()).collect())
                    .collect();
                self.copy(all.join("\n"));
            }
            _ => self.say("choose lines"),
        }
    }

    fn open_editor(self, s: &Sheet, at: At) {
        let Some((f, side, lines)) = self.lines_at(s, at) else {
            return;
        };
        // The checkout has the new side: from an old line on, the first that is there.
        let there = |n: u32| {
            let mut from = (f.hunks.iter().flat_map(|h| &h.lines)).skip_while(|l| l.old != Some(n));
            from.find_map(|l| l.new)
        };
        let lines = match side {
            Side::New => lines,
            Side::Old => lines.and_then(|(n, _)| there(n)).map(|n| (n, n)),
        };
        let id = s.opened.pr.id();
        let place = EditAt {
            path: f.path,
            line: lines.map_or(1, |(a, _)| a),
        };
        spawn_local(async move {
            match api::edit(&id, &place).await {
                Ok(root) => self.show_note(Note::new(icons::OUT, "opened in", root)),
                Err(e) => self.complain(e.to_string()),
            }
        });
    }
}

pub fn failed(t: &Talk) -> Vec<Check> {
    let bad = |c: &&Check| matches!(c.state, CheckState::Failed | CheckState::Cancelled);
    t.checks.iter().filter(bad).cloned().collect()
}

/// Whose thread it is and how it begins, to tell it from others.
fn gist(t: &Thread) -> String {
    let by = t.comments.first().map_or("", |c| &c.by);
    let short: String = t.gist.chars().take(60).collect();
    let more = if short.len() < t.gist.len() {
        "…"
    } else {
        ""
    };
    format!("{by}: {short}{more}")
}

/// An open PR as it is shown.
#[derive(Clone)]
pub struct Sheet {
    pub opened: Arc<Opened>,
    pub marks: Marks,
    pub talk: Option<Arc<Talk>>,
    filter: String,
    hide: bool,
    folds: HashMap<String, bool>,
    kept: Option<String>,
}

impl Sheet {
    pub fn left(&self, f: &FileDiff) -> usize {
        f.ids().filter(|i| !self.marks.contains(*i)).count()
    }

    /// Whether the threads' lines are those of the code on screen.
    fn placed(&self) -> bool {
        (self.talk.as_ref()).is_some_and(|t| t.head_sha == self.opened.pr.head_sha)
    }

    fn threads_of(&self, f: &FileDiff) -> impl Iterator<Item = &Thread> {
        let all = self.talk.iter().flat_map(|t| &t.threads);
        all.filter(move |t| t.path == f.path)
    }

    fn talked(&self, f: &FileDiff) -> bool {
        self.threads_of(f).any(|t| !t.resolved)
    }

    /// Threads on the lines of a hunk, each with its line's place there.
    pub fn threads_on(&self, f: &FileDiff, h: &Hunk) -> impl Iterator<Item = (usize, &Thread)> {
        let placed = self.placed();
        self.threads_of(f).filter(move |_| placed).filter_map(|t| {
            let line = t.line?;
            let at = h.lines.iter().position(|l| code::is_at(l, t.side, line))?;
            Some((at, t))
        })
    }

    fn open_on(&self, f: &FileDiff, h: &Hunk) -> impl Iterator<Item = &Thread> {
        self.threads_on(f, h)
            .filter(|(_, t)| !t.resolved)
            .map(|(_, t)| t)
    }

    /// Open threads of a file that are on none of its lines here.
    pub fn loose(&self, f: &FileDiff) -> Vec<Thread> {
        let on = |t: &Thread| {
            let mut hunks = f.hunks.iter();
            hunks.any(|h| self.threads_on(f, h).any(|(_, on)| on.id == t.id))
        };
        (self.threads_of(f).filter(|t| !t.resolved && !on(t)))
            .cloned()
            .collect()
    }

    /// Open threads on files that the PR no longer changes.
    pub fn elsewhere(&self) -> Vec<Thread> {
        let here = |t: &&Thread| self.opened.files.iter().any(|f| f.path == t.path);
        let all = self.talk.iter().flat_map(|t| &t.threads);
        all.filter(|t| !t.resolved && !here(t)).cloned().collect()
    }

    /// In the order they are on the page, with where that is.
    fn open_threads(&self) -> Vec<(At, Thread)> {
        let mut out = vec![];
        for file in self.shown() {
            let f = &self.opened.files[file];
            let head = At { file, hunk: None };
            out.extend(self.loose(f).into_iter().map(|t| (head, t)));
            for (i, h) in f.hunks.iter().enumerate() {
                let mut on: Vec<_> = (self.threads_on(f, h))
                    .filter(|(_, t)| !t.resolved)
                    .collect();
                on.sort_by_key(|(line, _)| *line);
                let at = At {
                    file,
                    hunk: Some(i),
                };
                out.extend(on.into_iter().map(|(_, t)| (at, t.clone())));
            }
        }
        out
    }

    /// Files that the filter leaves, as they are listed.
    fn listed(&self) -> impl DoubleEndedIterator<Item = usize> {
        (self.opened.files.iter().enumerate())
            .filter(|(_, f)| code::matches(&self.filter, f, self.left(f)))
            .map(|(i, _)| i)
    }

    /// The lines of those files, on screen or not.
    fn listed_ids(&self) -> Vec<String> {
        self.listed()
            .flat_map(|i| self.opened.files[i].ids().map(String::from))
            .collect()
    }

    /// Of those, the ones that what is reviewed leaves.
    pub fn shown(&self) -> Vec<usize> {
        let on = |f: &FileDiff| !self.hide || self.left(f) > 0 || self.is_kept(f) || self.talked(f);
        self.listed()
            .filter(|i| on(&self.opened.files[*i]))
            .collect()
    }

    fn is_kept(&self, f: &FileDiff) -> bool {
        self.kept.as_ref() == Some(&f.path)
    }

    /// The next or previous file of the list. One that is out of the way opens before it is passed,
    /// and from inside a file, up is to its own head.
    fn beside_file(&self, at: At, down: bool) -> Option<usize> {
        let inside = at.hunk.is_some();
        if down {
            let passed = self.shown().contains(&at.file);
            let next = |i: &usize| *i > at.file || *i == at.file && !passed;
            self.listed().find(next).or(self.listed().next_back())
        } else {
            let prev = |i: &usize| *i < at.file || *i == at.file && inside;
            self.listed().rfind(prev).or(self.listed().next())
        }
    }

    pub fn folded(&self, f: &FileDiff) -> bool {
        let long = f.generated || f.additions + f.deletions > LONG;
        self.folds.get(&f.path).copied().unwrap_or(long)
    }

    /// Where the cursor stops: hunks, and the heads of files without any on screen. `left`: only
    /// where something is, folded files too.
    fn stops(&self, left: bool) -> Vec<At> {
        let mut out = vec![];
        for file in self.shown() {
            let f = &self.opened.files[file];
            let is_left = |h: &Hunk| h.ids().any(|i| !self.marks.contains(i));
            if self.folded(f) || f.hunks.is_empty() {
                if !left || self.left(f) > 0 {
                    out.push(At { file, hunk: None });
                }
                continue;
            }
            if left && !f.meta_id.is_empty() && !self.marks.contains(&f.meta_id) {
                out.push(At { file, hunk: None });
            }
            for (i, h) in f.hunks.iter().enumerate() {
                let talked = || self.open_on(f, h).next().is_some();
                if is_left(h) || !left && (!self.hide || self.is_kept(f) || talked()) {
                    out.push(At {
                        file,
                        hunk: Some(i),
                    });
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three files of two hunks, the first and the last of them reviewed.
    fn sheet() -> Sheet {
        let line = |id: String| DiffLine {
            kind: Kind::New,
            old: None,
            new: Some(1),
            text: String::new(),
            noeol: false,
            id,
        };
        let file = |f: &str| FileDiff {
            path: f.into(),
            hunks: (0..2)
                .map(|h| Hunk {
                    lines: vec![line(format!("{f}{h}"))],
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let marks = ["a0", "a1", "c0", "c1"].map(String::from);
        Sheet {
            opened: Arc::new(Opened {
                pr: crate::marks::tests::pr("a", 1, None).pr,
                merge_base: String::new(),
                files: ["a", "b", "c"].map(file).into(),
                reviewed: vec![],
                before: None,
            }),
            marks: Arc::new(marks.into()),
            talk: None,
            filter: String::new(),
            hide: true,
            folds: HashMap::new(),
            kept: None,
        }
    }

    #[test]
    fn files_out_of_the_way_open_one_at_a_time() {
        let mut s = sheet();
        let head = |file| At { file, hunk: None };
        let on = |file, h| At {
            file,
            hunk: Some(h),
        };
        assert_eq!(s.shown(), [1]);
        // The first is listed and not shown: down opens it before it is passed.
        assert_eq!(s.beside_file(head(0), true), Some(0));
        s.kept = Some("a".into());
        assert_eq!(s.shown(), [0, 1]);
        assert_eq!(s.stops(false), [on(0, 0), on(0, 1), on(1, 0), on(1, 1)]);
        assert_eq!(s.stops(true), [on(1, 0), on(1, 1)]);
        assert_eq!(s.beside_file(on(0, 1), true), Some(1));
        assert_eq!(s.beside_file(on(0, 1), false), Some(0));
        s.kept = None;
        assert_eq!(s.beside_file(on(1, 0), true), Some(2));
        assert_eq!(s.beside_file(head(1), false), Some(0));
        // At the ends it stays, and the filter holds.
        s.kept = Some("c".into());
        assert_eq!(s.beside_file(head(2), true), Some(2));
        s.filter = "b".into();
        assert_eq!(s.beside_file(head(2), true), Some(1));
    }

    #[test]
    fn all_is_what_the_filter_leaves_also_out_of_the_way() {
        let mut s = sheet();
        assert_eq!(s.listed_ids(), ["a0", "a1", "b0", "b1", "c0", "c1"]);
        s.filter = "a".into();
        assert_eq!(s.listed_ids(), ["a0", "a1"]);
    }
}
