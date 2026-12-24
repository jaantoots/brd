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
use crate::mode::Mode;
use crate::undo::Note;
use crate::{api, dom, marks};
use code::{Chosen, Side};
pub use keys::{BOARD, Do, find};
pub use page::Page;

const HIDE: &str = "brd.review.all";

/// Where you are: a file, and a hunk of it or its head.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct At {
    pub file: usize,
    pub hunk: Option<usize>,
}

type Marks = Arc<HashSet<String>>;

/// Of a file, on one side, from and to; all of it without them.
type Lines = (FileDiff, Side, Option<(u32, u32)>);

#[derive(Clone, Copy)]
pub struct Review {
    /// The PRs read so far, by key.
    opened: RwSignal<HashMap<String, Arc<Opened>>>,
    marks: RwSignal<HashMap<String, Marks>>,
    /// Being read, and what went wrong.
    reading: RwSignal<HashSet<String>>,
    failed: RwSignal<HashMap<String, String>>,
    undo: StoredValue<HashMap<String, Vec<Marking>>>,
    /// Where you were in each.
    places: StoredValue<HashMap<String, At>>,

    pub filter: RwSignal<String>,
    /// Keep what is reviewed out of the way.
    hide: RwSignal<bool>,
    at: RwSignal<At>,
    chosen: RwSignal<Option<Chosen>>,
    /// Files you folded or unfolded yourself, by path.
    folds: RwSignal<HashMap<String, bool>>,
    /// Files shown though reviewed.
    kept: RwSignal<HashSet<String>>,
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
            rv.filter.set(String::new());
            rv.folds.update(HashMap::clear);
            rv.kept.update(HashSet::clear);
            rv.whole.update(HashSet::clear);
            rv.gaps.update(HashMap::clear);
            if let Some(id) = &now {
                self.arrive(id.clone());
            }
            now
        });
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
        let row = self.row_now()?;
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
            Do::Refresh => return self.read(id, true),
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
                let heads: Vec<At> = (s.shown().into_iter())
                    .map(|file| At { file, hunk: None })
                    .collect();
                // From inside a file, up is to its own head.
                self.step_to(&heads, at, act == Do::NextFile);
            }
            Do::NextLeft | Do::PrevLeft => self.next_left(&s, at, act == Do::NextLeft),
            Do::Toggle => self.toggle_here(&s, at),
            Do::ToggleFile => {
                if let Some(f) = s.opened.files.get(at.file) {
                    let on = self.toggle(f.ids().map(String::from).collect());
                    if on == Some(true) {
                        self.after(at.file, None);
                    }
                }
            }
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
                rv.kept.update(HashSet::clear);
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
            Do::Editor => self.open_editor(&s, at),
            Do::CopyRef | Do::CopyLink | Do::CopyCode => self.copy_lines(act, &s, at),
            Do::Back | Do::Keys | Do::Refresh | Do::Browse | Do::Up | Do::Down => {}
        }
    }

    /// The choice of lines, the filter, the map, then the page.
    fn leave_review(self) {
        let rv = self.review;
        if rv.chosen.get_untracked().is_some() {
            rv.chosen.set(None);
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
        self.review.at.set(at);
        page::scroll_to(Some(at));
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

    fn mark_lines(self, id: PrId, m: Marking) {
        let rv = self.review;
        rv.marks.update(|all| {
            let marks = Arc::make_mut(all.entry(id.key()).or_default());
            for i in &m.ids {
                if m.on {
                    marks.insert(i.clone());
                } else {
                    marks.remove(i);
                }
            }
        });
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
            let got = api::mark_lines(&id, &m).await;
            rv.unsaved.update_value(|u| _ = u.remove(0));
            if let Err(e) = got {
                // What the page shows is no longer what is kept: go by that.
                rv.unsaved
                    .update_value(|u| u.retain(|(other, _)| *other != id));
                rv.undo.update_value(|u| _ = u.remove(&id.key()));
                self.complain(format!("not marked: {e}"));
                self.read(id, true);
            }
        }
        rv.saving.set_value(false);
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
            (self.review.kept).update(|k| _ = k.insert(f.path.clone()));
            let all = (0..f.hunks.len()).map(|h| (f.path.clone(), h));
            self.review.whole.update(|w| w.extend(all));
        }
        self.go_to(At { file, hunk: None });
    }

    // ---- lines as text ----

    /// The lines chosen, else those the hunk changes, else the file.
    fn lines_at(self, s: &Sheet, at: At) -> Option<Lines> {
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
                    return self.say("the file isn't here yet");
                };
                let all: Vec<String> = (text.iter().skip(a as usize - 1))
                    .take((b + 1 - a) as usize)
                    .map(|l| l.iter().map(|(_, s)| s.as_str()).collect())
                    .collect();
                self.copy(all.join("\n"));
            }
            _ => self.say("choose lines first"),
        }
    }

    fn open_editor(self, s: &Sheet, at: At) {
        let Some((f, _, lines)) = self.lines_at(s, at) else {
            return;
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

/// An open PR as it is shown.
#[derive(Clone)]
pub struct Sheet {
    pub opened: Arc<Opened>,
    pub marks: Marks,
    filter: String,
    hide: bool,
    folds: HashMap<String, bool>,
    kept: HashSet<String>,
}

impl Sheet {
    pub fn left(&self, f: &FileDiff) -> usize {
        f.ids().filter(|i| !self.marks.contains(*i)).count()
    }

    /// Files that the filter and what is reviewed leave.
    pub fn shown(&self) -> Vec<usize> {
        let on = |f: &FileDiff| {
            let left = self.left(f);
            (left > 0 || !self.hide || self.kept.contains(&f.path))
                && code::matches(&self.filter, f, left)
        };
        (self.opened.files.iter().enumerate())
            .filter(|(_, f)| on(f))
            .map(|(i, _)| i)
            .collect()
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
                if is_left(h) || !(left || self.hide) {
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
