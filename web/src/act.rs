//! Doing things: what each key runs, what a prompt submits, and the writes behind them.

use std::future::Future;

use brd_model::{Write, *};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::app::{App, Beside, Pane, Place, Said};
use crate::groups::{self, Section, Sel};
use crate::keys::{self, Act, url_of};
use crate::mode::{self, Choice, Draft, Known, Mode, Pick};
use crate::moves::{self, Do};
use crate::undo::{self, Back, Done};
use crate::{api, dom};

impl App {
    pub fn run(self, act: Act, key: &str) {
        let key_of = keys::of(act);
        if !untrack(|| self.applies(key_of.applies)) {
            return self.say(format!("{} does nothing here", keys::shown(key)));
        }
        self.said.set(None);
        let lines = || self.lines.get_untracked();
        let sel = self.sel.get_untracked();
        match act {
            Act::Down => self.go(groups::step(&lines(), sel, 1)),
            Act::Up => self.go(groups::step(&lines(), sel, -1)),
            Act::Top => self.go(groups::step(&lines(), sel, -9999)),
            Act::Bottom => self.go(groups::step(&lines(), sel, 9999)),
            Act::NextGroup => self.go(groups::jump(&lines(), sel, true)),
            Act::PrevGroup => self.go(groups::jump(&lines(), sel, false)),
            Act::ScrollDown => dom::scroll_panel(self.pane.get_untracked(), 1.0),
            Act::ScrollUp => dom::scroll_panel(self.pane.get_untracked(), -1.0),
            Act::Open => self.enter(),
            Act::Back => self.back(),
            Act::Pane => self.next_pane(),
            Act::Side => self.side(),
            Act::Queue => self.fold(Section::Queue),
            Act::Aside => self.fold(Section::Aside),
            Act::Epics => self.layout.update(|l| l.by_epic = !l.by_epic),
            Act::Keys => self.map.update(|m| *m = !*m),
            Act::Go => self.going.set(true),
            Act::Filter => {
                self.ask(Mode::Filter);
                self.text.set(self.filter.get_untracked());
            }
            Act::Command => self.ask(Mode::Command),
            Act::Boards => {
                self.ask(Mode::Board);
                // `b` then Enter goes to the next one.
                let n = self.boards.with_untracked(Vec::len).max(1);
                self.hot.update(|h| *h = (*h + 1) % n);
            }
            Act::New => self.ask(Mode::NewTitle),
            Act::Undo => self.undo(),
            Act::Sync => self.sync(),
            _ => {
                if let Some(r) = self.row_now() {
                    self.run_on(act, key, &r);
                }
            }
        }
    }

    fn run_on(self, act: Act, key: &str, r: &Row) {
        let id = r.id;
        match act {
            Act::Move => {
                if let Some(n) = r.next.iter().find(|n| n.turn == Turn::You) {
                    self.make(r, n);
                }
            }
            Act::Choose => {
                let i: usize = key.parse().unwrap_or(0);
                if let Some(a) = moves::open_ask(r)
                    && let Some(option) = a.options.get(i.wrapping_sub(1))
                {
                    self.answer(id, a.id, option.clone());
                }
            }
            Act::Reply => self.ask(Mode::Reply(id)),
            Act::Status => self.ask(Mode::Status(id)),
            Act::Assign => {
                self.found.set(vec![]);
                self.ask(Mode::Assign(id));
            }
            Act::Priority => self.ask(Mode::Priority(id)),
            Act::Comment => self.ask(Mode::Comment(id)),
            Act::Hold => self.hold(r),
            Act::Close => self.ask(Mode::Outcome(id)),
            Act::Ack => self.ack(id),
            Act::Diff => self.diff(id),
            Act::Ticket => self.write(id, "creating its ticket".into(), async move {
                api::ticket(id).await?;
                Ok(Back::No("the ticket is in Jira; close it there"))
            }),
            Act::Release => self.write(id, "claim released".into(), async move {
                api::release(id).await?;
                Ok(Back::No("the agent must claim it again itself"))
            }),
            Act::Drop => {
                let ops: Vec<i64> = moves::failed(r).map(|o| o.id).collect();
                self.write(id, "refused write dropped".into(), async move {
                    for op in ops {
                        api::op(op, "drop").await?;
                    }
                    Ok(Back::No("a dropped write must be made again"))
                });
            }
            Act::CopyKey => self.copy(r.name()),
            Act::CopyUrl => self.copy(url_of(r).unwrap_or_default().into()),
            Act::Browse => dom::open_url(url_of(r).unwrap_or_default()),
            Act::GoPr => {
                let named = r.next.iter().find_map(|n| {
                    let on = n.target.as_deref()?;
                    r.prs.iter().find(|p| p.pr.id().short() == on)
                });
                if let Some(p) = named.or(r.prs.first()) {
                    dom::open_url(&p.pr.url);
                }
            }
            Act::GoDoc => self.open_doc(id),
            Act::GoSentry => {
                if let Some(s) = r.sentry.iter().max_by_key(|s| s.last_seen.as_str()) {
                    dom::open_url(&s.url);
                }
            }
            _ => unreachable!("{act:?} is not about an item"),
        }
    }

    // ---- moves ----

    /// Make a move that is yours.
    pub fn make(self, r: &Row, n: &Next) {
        let id = r.id;
        match moves::of(r, n).act {
            Do::Answer(ask, text) => self.answer(id, ask, text),
            Do::Reply => self.ask(Mode::Reply(id)),
            Do::Retry(ops) => self.write(id, "tried again".into(), async move {
                for op in &ops {
                    api::op(*op, "retry").await?;
                }
                Ok(Back::Ops(ops))
            }),
            Do::Url(url) => dom::open_url(&url),
            Do::Doc => self.open_doc(id),
            Do::Done => {
                self.ask(Mode::Status(id));
                self.warm(|c| c.pick == Pick::Status(Phase::Done));
            }
            Do::Close => {
                self.ask(Mode::Outcome(id));
                self.warm(|c| c.pick == Pick::Outcome(Outcome::Fixed));
            }
            Do::Ack => self.ack(id),
            Do::Chase => self.hold(r),
            Do::Push => self.push(id, PushRequest::default()),
            Do::Diff => self.show_diff(id),
            Do::Show => self.open(Some(id)),
            Do::Nothing => {}
        }
    }

    fn open_doc(self, id: i64) {
        spawn_local(async move {
            match self.detail_now(id).await {
                Ok(d) => match d.doc.as_ref().and_then(|d| d.url.as_deref()) {
                    Some(url) => dom::open_url(url),
                    None => self.complain("the doc has no address: its checkout has no git host"),
                },
                Err(e) => self.complain(e.to_string()),
            }
        });
    }

    pub fn answer(self, id: i64, ask: i64, text: String) {
        self.write(id, format!("answered “{text}”"), async move {
            api::answer(ask, &text).await?;
            Ok(Back::No("the agent has the answer already"))
        });
    }

    fn ack(self, id: i64) {
        self.write(id, "seen".into(), async move {
            Ok(Back::Mark(api::ack(id).await?))
        });
    }

    fn hold(self, r: &Row) {
        self.ask(Mode::HoldOn(r.id));
        if let Some(on) = r.waiting.as_ref().and_then(|w| w.on.clone()) {
            self.text.set(on);
        }
    }

    fn push(self, id: i64, p: PushRequest) {
        let what = if p.description {
            "description sent to Jira"
        } else {
            "fields sent to Jira"
        };
        self.write(id, what.into(), async move {
            let ops = api::push(id, &p).await?;
            Ok(if p.description && !ops.is_empty() {
                Back::No("Jira's history has the old text")
            } else {
                Back::ops(ops)
            })
        });
    }

    fn show_diff(self, id: i64) {
        self.armed.set(false);
        self.open(Some(id));
        self.beside.set(Some(Beside::Diff));
    }

    /// `=`: first shows what would change, then writes it.
    pub fn diff(self, id: i64) {
        if self.beside.get_untracked() != Some(Beside::Diff) {
            return self.show_diff(id);
        }
        let Some(d) = untrack(|| self.detail(id)) else {
            return;
        };
        let fields = moves::fields(&d.row).count() > 0;
        match d.projection.as_ref().filter(|p| changes(p)) {
            None if fields => self.push(id, PushRequest::default()),
            None => self.say("Jira already says what the doc does"),
            Some(p) if p.edited && !self.armed.get_untracked() => self.armed.set(true),
            Some(p) => {
                self.armed.set(false);
                let p = PushRequest {
                    description: true,
                    force: p.edited,
                };
                self.push(id, p);
            }
        }
    }

    // ---- writes ----

    /// Run a write, read the result back at once, and remember how to undo it.
    fn write(self, id: i64, words: String, f: impl Future<Output = api::Result<Back>> + 'static) {
        let row = untrack(|| self.row_of(id));
        let was_mine = row.as_ref().is_some_and(|r| moves::mine(r));
        let words = match row {
            Some(r) => format!("{} {words}", r.name()),
            None => words,
        };
        spawn_local(async move {
            match f.await {
                Ok(Back::Ops(ops)) if ops.is_empty() => self.say(format!("{words}: already so")),
                Ok(back) => {
                    self.did(Done {
                        item: id,
                        words,
                        back,
                    });
                    if was_mine {
                        self.acted_on(id);
                    }
                }
                Err(e) => self.complain(e.to_string()),
            }
            self.refresh();
        });
    }

    fn did(self, d: Done) {
        self.said.set(Some(Said {
            words: d.words.clone(),
            bad: false,
            undo: d.back.possible(),
        }));
        self.done.update(|all| all.push(d));
    }

    fn undo(self) {
        let Some(last) = self.done.try_update(Vec::pop).flatten() else {
            return;
        };
        spawn_local(async move {
            match undo::undo(&last).await {
                Ok(()) => {
                    self.say(format!("undone: {}", last.words));
                    if !last.back.deletes() {
                        self.show(last.item);
                    }
                }
                Err(e) => self.complain(format!("not undone, {}: {e}", last.words)),
            }
            self.refresh();
        });
    }

    fn copy(self, text: String) {
        let _ = window().navigator().clipboard().write_text(&text);
        self.say(format!("copied {text}"));
    }

    fn sync(self) {
        if self.syncing.get_untracked() {
            return;
        }
        self.syncing.set(true);
        let slug = self.slug();
        spawn_local(async move {
            if let Err(e) = api::sync(&slug).await {
                self.complain(e.to_string());
            }
            self.syncing.set(false);
            self.refresh();
        });
    }

    // ---- getting around ----

    fn enter(self) {
        match self.sel.get_untracked() {
            Some(Sel::Fold(s)) => self.fold(s),
            Some(Sel::Item(id)) if self.opened().is_none() => self.open(Some(id)),
            Some(Sel::Item(_)) => self.focus(Pane::Item),
            None => {}
        }
    }

    pub fn fold(self, s: Section) {
        self.layout.update(|l| {
            let open = match s {
                Section::Queue => &mut l.queue,
                _ => &mut l.aside,
            };
            *open = !*open;
        });
        // On its line, so the same key or Enter folds it again; by epic it opened elsewhere.
        let at = Some(Sel::Fold(s));
        if self
            .lines
            .with_untracked(|l| l.iter().any(|l| l.sel() == at))
        {
            self.go(at);
        }
    }

    /// One step out: the second panel, the item, the map, the filter.
    fn back(self) {
        if self.beside.get_untracked().is_some() {
            self.beside.set(None);
            self.armed.set(false);
            if self.pane.get_untracked() == Pane::Side {
                self.focus(Pane::Item);
            }
        } else if self.pane.get_untracked() != Pane::List {
            self.focus(Pane::List);
        } else if self.opened().is_some() {
            self.open(None);
        } else if self.map.get_untracked() {
            self.map.set(false);
        } else {
            self.set_filter(String::new());
        }
    }

    pub fn focus(self, p: Pane) {
        self.pane.set(p);
        dom::focus_pane(p);
    }

    fn next_pane(self) {
        let side = self.beside.get_untracked().is_some();
        self.focus(match self.pane.get_untracked() {
            Pane::List if self.opened().is_some() => Pane::Item,
            Pane::Item if side => Pane::Side,
            _ => Pane::List,
        });
    }

    fn side(self) {
        let Some(id) = self.at_now() else { return };
        let differs = untrack(|| self.detail(id)).is_some_and(|d| {
            moves::fields(&d.row).count() > 0 || d.projection.as_ref().is_some_and(changes)
        });
        self.open(Some(id));
        self.armed.set(false);
        self.beside.update(|b| {
            *b = Some(match b {
                None | Some(Beside::Activity) if differs => Beside::Diff,
                _ => Beside::Activity,
            })
        });
    }

    // ---- prompts ----

    pub fn ask(self, m: Mode) {
        self.said.set(None);
        let draft = (m.draft()).and_then(|d| self.drafts.with_value(|all| all.get(&d).cloned()));
        self.text.set(draft.unwrap_or_default());
        self.mode.set(Some(m));
        self.warm(|c| c.now);
        dom::focus_prompt();
    }

    /// Highlight the first choice that fits.
    fn warm(self, f: impl Fn(&Choice) -> bool) {
        let at = untrack(|| self.choices()).iter().position(f);
        self.hot.set(at.unwrap_or(0));
    }

    /// What the open prompt offers. Tracks.
    pub fn choices(self) -> Vec<Choice> {
        let Some(m) = self.mode.get() else {
            return vec![];
        };
        let row = m.item().and_then(|id| self.row_of(id));
        let view = self.view.get();
        let mut out = mode::choices(
            &m,
            &Known {
                row: row.as_deref(),
                people: view.as_ref().map_or(&[], |v| &v.people),
                found: &self.found.get(),
                rows: view.as_ref().map_or(&[], |v| &v.rows),
                boards: &self.boards.get(),
                slug: &self.place.with(|p| p.slug.clone()),
                text: &self.text.get(),
                now: self.now.get_untracked(),
            },
        );
        for c in &mut out {
            if let Pick::Run(act) = c.pick {
                c.on = self.applies(keys::of(act).applies);
            }
        }
        out.sort_by_key(|c| !c.on);
        out
    }

    /// Close the prompt, keeping its text for next time.
    pub fn leave(self) {
        if let Some(d) = self.mode.with_untracked(|m| m.as_ref()?.draft()) {
            let text = self.text.get_untracked();
            self.drafts.update_value(|all| _ = all.insert(d, text));
        }
        self.mode.set(None);
        dom::focus_pane(self.pane.get_untracked());
    }

    /// Close the prompt with its text used.
    fn finish(self) {
        self.text.set(String::new());
        self.leave();
    }

    pub fn set_filter(self, text: String) {
        self.layout.update(|l| l.filter = Filter::parse(&text));
        self.filter.set(text);
    }

    pub fn typed(self, text: String) {
        self.hot.set(0);
        match self.mode.get_untracked() {
            Some(Mode::Filter) => self.set_filter(text.clone()),
            Some(Mode::Assign(_)) => self.look_up(text.clone()),
            _ => {}
        }
        self.text.set(text);
    }

    /// Ask Jira who that is, once typing pauses.
    fn look_up(self, q: String) {
        if q.trim().is_empty() {
            return;
        }
        let slug = self.slug();
        spawn_local(async move {
            gloo_timers::future::TimeoutFuture::new(180).await;
            let still = || self.text.with_untracked(|t| *t == q);
            if !still() {
                return;
            }
            match api::people(&slug, q.trim()).await {
                Ok(p) if still() => self.found.set(p),
                Ok(_) => {}
                Err(e) => self.complain(e.to_string()),
            }
        });
    }

    pub fn choose(self, pick: Pick) {
        let Some(m) = self.mode.get_untracked() else {
            return;
        };
        let id = m.item().unwrap_or_default();
        let row = untrack(|| self.row_of(id));
        self.finish();
        match pick {
            Pick::Status(p) => self.set_field(id, Write::Status(p), format!("→ {}", p.name())),
            Pick::Assignee(p) => {
                let who = p.as_ref().map_or("nobody".into(), |p| p.name.clone());
                self.set_field(id, Write::Assignee(p), format!("→ {who}"));
            }
            Pick::Priority(p) => {
                let was = row.and_then(|r| r.priority);
                if was == Some(p) {
                    return self.say(format!("already {}", p.name().to_lowercase()));
                }
                self.write(id, format!("→ {} priority", p.name()), async move {
                    api::priority(id, p).await?;
                    Ok(was.map_or(Back::No("it had no priority to go back to"), Back::Priority))
                });
            }
            Pick::Outcome(o) => {
                let ticket = row.is_some_and(|r| r.links.iter().any(|l| l.kind == "jira"));
                match o {
                    Outcome::HandedOff => self.ask(Mode::Went(id, o)),
                    Outcome::Recorded if !ticket => self.ask(Mode::Went(id, o)),
                    o => self.close(id, o, None, None),
                }
            }
            Pick::Reopen => {
                let was = row.and_then(|r| r.closed.clone());
                let to = |closed| ItemPatch {
                    closed: Some(closed),
                    ..Default::default()
                };
                self.patch(id, "reopened".into(), to(None), to(was));
            }
            Pick::Who(who) => self.ask(Mode::HoldUntil(id, who)),
            Pick::Resume => self.wait(id, None),
            Pick::Until(until) => {
                if let Mode::HoldUntil(_, who) = m {
                    let on = Some(who).filter(|w| !w.is_empty());
                    self.wait(id, Some(Waiting { on, until }));
                }
            }
            Pick::Board(slug) => self.navigate(&Place { slug, item: None }, false),
            Pick::Run(act) => self.run(act, keys::of(act).keys[0]),
        }
    }

    fn set_field(self, id: i64, w: Write, words: String) {
        self.write(id, words, async move {
            Ok(Back::ops(api::write(id, &w).await?))
        });
    }

    fn patch(self, id: i64, words: String, to: ItemPatch, back: ItemPatch) {
        self.write(id, words, async move {
            api::patch(id, &to).await?;
            Ok(Back::Patch(back))
        });
    }

    fn wait(self, id: i64, to: Option<Waiting>) {
        let words = match &to {
            Some(Waiting { on, until }) => {
                let on = on.as_ref().map_or(String::new(), |o| format!(" on {o}"));
                let until = until
                    .as_ref()
                    .map_or(String::new(), |u| format!(" until {u}"));
                format!("waits{on}{until}")
            }
            None => "waits no longer".into(),
        };
        let was = untrack(|| self.row_of(id)).and_then(|r| r.waiting.clone());
        let set = |w| ItemPatch {
            waiting: Some(w),
            ..Default::default()
        };
        self.patch(id, words, set(to), set(was));
    }

    fn close(self, id: i64, outcome: Outcome, to: Option<String>, link: Option<String>) {
        let row = untrack(|| self.row_of(id));
        let (closed, waiting) = row.map_or((None, None), |r| (r.closed.clone(), r.waiting.clone()));
        let words = format!("closed: {}", outcome.name().to_lowercase());
        self.write(id, words, async move {
            if let Some(url) = link {
                api::link(id, &url).await?;
            }
            let at = None;
            let to = ItemPatch {
                closed: Some(Some(Closed { outcome, to, at })),
                ..Default::default()
            };
            api::patch(id, &to).await?;
            Ok(Back::Patch(ItemPatch {
                closed: Some(closed),
                waiting: Some(waiting),
                ..Default::default()
            }))
        });
    }

    /// Enter in a prompt.
    pub fn submit(self) {
        let Some(m) = self.mode.get_untracked() else {
            return;
        };
        let typed = self.text.with_untracked(|t| t.trim().to_string());
        let at = self.hot.get_untracked();
        let hot = untrack(|| self.choices()).into_iter().nth(at);
        match m {
            Mode::Filter => {
                self.mode.set(None);
                self.focus(Pane::List);
            }
            Mode::Comment(id) if !typed.is_empty() => {
                self.finish();
                self.write(id, "commented".into(), async move {
                    api::write(id, &Write::Comment(typed)).await?;
                    Ok(Back::No("the comment is on the ticket; delete it there"))
                });
            }
            Mode::Reply(id) if !typed.is_empty() => {
                self.finish();
                let row = untrack(|| self.row_of(id));
                if let Some(a) = row.as_deref().and_then(moves::open_ask) {
                    self.answer(id, a.id, typed);
                }
            }
            // What is typed wins over a name that only contains it.
            Mode::HoldOn(id) => match hot {
                Some(c) if typed.is_empty() || at > 0 => self.choose(c.pick),
                _ if typed.is_empty() => {}
                _ => {
                    self.finish();
                    self.ask(Mode::HoldUntil(id, typed));
                }
            },
            Mode::HoldUntil(..) => match crate::time::until(self.now.get_untracked(), &typed) {
                Some(d) => self.choose(Pick::Until(Some(d))),
                None => match hot {
                    Some(c) => self.choose(c.pick),
                    None => self.complain("a date: 12-28, mon, tomorrow or +3"),
                },
            },
            Mode::Went(id, o) => {
                let site = untrack(|| self.site());
                match o {
                    Outcome::HandedOff if typed.is_empty() => {}
                    Outcome::HandedOff => {
                        self.finish();
                        self.close(id, o, Some(typed), None);
                    }
                    _ => match mode::went(&typed, site.as_deref()) {
                        Some(url) => {
                            self.finish();
                            self.close(id, o, None, Some(url));
                        }
                        None => self.complain("a ticket key or its URL"),
                    },
                }
            }
            Mode::NewTitle if !typed.is_empty() => {
                self.finish();
                self.ask(Mode::NewMore(Draft {
                    title: typed,
                    ..Default::default()
                }));
            }
            Mode::NewMore(mut new) => {
                if typed.is_empty() {
                    self.finish();
                    return self.create(new);
                }
                if mode::http(&typed).is_some() {
                    new.links.push(typed);
                } else if typed.chars().count() > BRIEF_MAX {
                    return self.complain(format!("at most {BRIEF_MAX} characters"));
                } else {
                    new.brief = Some(typed);
                }
                self.ask(Mode::NewMore(new));
            }
            _ => {
                if let Some(c) = hot {
                    self.choose(c.pick);
                }
            }
        }
    }

    fn create(self, draft: Draft) {
        let slug = self.slug();
        spawn_local(async move {
            let new = NewItem {
                title: draft.title.clone(),
                brief: draft.brief.clone(),
                links: draft.links.clone(),
            };
            match api::create(&slug, &new).await {
                Ok(row) => {
                    self.did(Done {
                        item: row.id,
                        words: format!("new item “{}”", row.title),
                        back: Back::Patch(ItemPatch {
                            deleted: Some(true),
                            ..Default::default()
                        }),
                    });
                    self.expect(row.id);
                }
                Err(e) => {
                    // Nothing typed is lost to a refusal.
                    self.ask(Mode::NewMore(draft));
                    self.complain(e.to_string());
                }
            }
            self.refresh();
        });
    }
}

/// The description differs by more than a round trip through Jira does.
pub fn changes(p: &Projection) -> bool {
    derive::hash(&p.have) != derive::hash(&p.want)
}
