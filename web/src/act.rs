//! Doing things: what each key runs, what a prompt submits, and the writes behind them.

use std::future::Future;

use brd_model::{Write, *};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::app::{App, Beside, End, Pane, Place, Sent, storage};
use crate::facts;
use crate::groups::{self, Sel};
use crate::keys::{self, Act, url_of};
use crate::mode::{self, Choice, Known, Mode, Pick, Steps};
use crate::undo::{self, Back, Done, Note};
use crate::{api, dom, icons};

/// Where the browser keeps the agent started last.
const AGENT: &str = "brd.agent";

impl App {
    pub fn run(self, act: Act, key: &str) {
        if !self.applies_now(act) {
            let note = Note::plain("not here").on(keys::shown(key).into());
            return self.show_note(note);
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
            Act::Look => match (sel, self.opened()) {
                (Some(Sel::Fold(s)), _) => self.fold(s),
                (_, None) => self.open(self.at_now()),
                (_, Some(_)) => {
                    self.beside.set(None);
                    self.focus(Pane::List);
                    self.open(None);
                }
            },
            Act::Unread => self.next_unread(),
            Act::ScrollDown => dom::scroll_panel(self.pane.get_untracked(), 1.0),
            Act::ScrollUp => dom::scroll_panel(self.pane.get_untracked(), -1.0),
            Act::Open => self.enter(),
            Act::Back => self.back(),
            Act::Pane => self.next_pane(),
            Act::Side => self.side(),
            Act::Ideas => self.fold(Status::Idea),
            Act::Hidden => self.fold(Status::Hidden),
            Act::Closed => self.fold(Status::Closed),
            Act::Epics => self.layout.update(|l| l.by_epic = !l.by_epic),
            Act::Keys => self.map.update(|m| *m = !*m),
            Act::Go => self.going.set(true),
            Act::Filter => {
                let filter = untrack(|| self.filter());
                if filter.is_empty() {
                    self.before_filter.set_value(sel);
                }
                self.ask(Mode::Filter);
                self.text.set(filter);
            }
            Act::Command => self.ask(Mode::Command),
            Act::Boards => {
                self.ask(Mode::Board);
                // `b` then Enter goes to where something is asked or new, else to the next one.
                match untrack(|| self.next_board()) {
                    Some(b) => self.warm(|c| c.pick == Pick::Board(b.board.slug.clone())),
                    None => self.step_choice(1),
                }
            }
            Act::New => self.ask(Mode::New(self.unfinished.get_value())),
            Act::Undo => self.undo(),
            Act::Sync => self.sync(),
            Act::AnyPr => self.ask(Mode::AnyPr),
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
            Act::Choose => {
                let i: usize = key.parse().unwrap_or(0);
                if let Some(a) = facts::open_ask(r)
                    && let Some(option) = a.options.get(i.wrapping_sub(1))
                {
                    self.answer(id, a.id, option.clone());
                }
            }
            Act::Reply => self.ask(match facts::open_ask(r) {
                Some(a) => Mode::Reply(id, a.id),
                None => Mode::Tell(id),
            }),
            Act::Link => self.ask(Mode::Link(id)),
            Act::Edit => {
                let was = [r.title.clone(), r.brief.clone()];
                self.ask(Mode::Edit(id, was.clone(), Steps::of(was)));
            }
            Act::Status => self.ask(Mode::Status(id)),
            Act::Assign => {
                self.found.set(Default::default());
                self.ask(Mode::Assign(id));
            }
            Act::Priority => self.ask(Mode::Priority(id)),
            Act::Comment => self.ask(Mode::Comment(id)),
            Act::Prompt => self.prepare(id),
            Act::Hold => self.hold(r),
            Act::Close => self.ask(Mode::Outcome(id)),
            Act::Hide => self.hide(r),
            Act::Ack => self.write(id, Note::new(icons::CLOSED, "seen", ""), async move {
                Ok(Back::Mark(api::ack(id).await?))
            }),
            Act::Diff => self.diff(id),
            Act::Ticket => self.ask(Mode::Ticket(id)),
            Act::Release => self.write(
                id,
                Note::new(icons::WORKING, "claim released", ""),
                async move {
                    api::release(id).await?;
                    Ok(Back::No("the agent must claim it again itself"))
                },
            ),
            Act::Retry => self.ask(Mode::Retry(id)),
            Act::Mark => self.ask(Mode::Mark(id)),
            Act::Draft => self.ask(Mode::Draft(id)),
            Act::Drop => self.drop_refused(r),
            Act::CopyKey => self.copy(r.name()),
            Act::CopyUrl => self.copy(url_of(r).unwrap_or_default().into()),
            Act::Browse => dom::open_url(url_of(r).unwrap_or_default()),
            Act::Code => self.start_review(r),
            Act::GoPr => match mode::open_prs(r)[..] {
                [] => dom::open_url(r.prs.first().map_or("", |p| &p.pr.url)),
                [p] => dom::open_url(&p.pr.url),
                _ => self.ask(Mode::Prs(id)),
            },
            Act::GoDoc => self.open_doc(id),
            Act::GoSentry => {
                if let Some(s) = r.sentry.iter().max_by_key(|s| s.last_seen.as_str()) {
                    dom::open_url(&s.url);
                }
            }
            _ => unreachable!("{act:?} is not about an item"),
        }
    }

    /// The next item with news, in a folded group if need be.
    fn next_unread(self) {
        let unread = |id| untrack(|| self.row_of(id)).is_some_and(|r| r.unread);
        let lines = self.lines.get_untracked();
        if let Some(to) = groups::next_that(&lines, self.sel.get_untracked(), unread) {
            return self.go(Some(to));
        }
        let hidden = (self.view).with_untracked(|v| {
            let rows = &v.as_ref()?.rows;
            let folded = |r: &&std::sync::Arc<Row>| {
                r.unread && !lines.iter().any(|l| l.sel() == Some(Sel::Item(r.id)))
            };
            rows.iter().find(folded).map(|r| r.id)
        });
        match hidden {
            Some(id) => self.show(id),
            None => self.say("nothing new"),
        }
    }

    fn drop_refused(self, r: &Row) {
        let ops: Vec<i64> = facts::failed(r).map(|o| o.id).collect();
        self.write(r.id, Note::new(icons::FAIL, "dropped", ""), async move {
            for op in ops {
                api::op(op, "drop").await?;
            }
            Ok(Back::No("a dropped write must be made again"))
        });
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
        // Chosen after all, while a reply was being typed.
        if (self.mode).with_untracked(|m| matches!(m, Some(Mode::Reply(_, a)) if *a == ask)) {
            self.leave();
        }
        self.write(
            id,
            Note::new(icons::ANSWER, "answered", &text),
            async move {
                api::answer(ask, &text).await?;
                Ok(Back::No("the agent has the answer already"))
            },
        );
    }

    /// Whether it worked shows only once Jira has answered.
    fn retry(self, r: &Row) {
        let id = r.id;
        // Trying a description again could overwrite what was written there since.
        if facts::failed(r).any(|o| matches!(o.write, Write::Description(_))) {
            return self.show_diff(id);
        }
        let ops: Vec<i64> = facts::failed(r).map(|o| o.id).collect();
        let written = |op: i64| {
            let what = (r.ops.iter()).find(|o| o.id == op).map(|o| o.write.field());
            End::Retried(Box::new(Done {
                item: id,
                note: Note::new(icons::UP, "written", what.unwrap_or_default()).on(r.name()),
                back: Back::Ops(vec![op]),
            }))
        };
        let all: Vec<(i64, End)> = ops.iter().map(|op| (*op, written(*op))).collect();
        self.tell(
            Some(id),
            Note::new(icons::RETRY, "trying again", "").on(r.name()),
            false,
            false,
        );
        spawn_local(async move {
            for (op, end) in all {
                match api::op(op, "retry").await {
                    Ok(_) => self.track(op, id, end),
                    Err(e) => self.refused(id, e.to_string()),
                }
            }
            self.refresh();
        });
    }

    /// Say how a write ends that Jira has yet to take.
    fn track(self, op: i64, item: i64, end: End) {
        let from = self.next_round();
        let sent = Sent {
            op,
            item,
            from,
            end,
        };
        self.sent.update_value(|all| all.push(sent));
    }

    fn hold(self, r: &Row) {
        self.ask(Mode::HoldOn(r.id));
        if let Some(on) = r.waiting.as_ref().and_then(|w| w.on.clone()) {
            self.text.set(on);
        }
    }

    /// Ask for a new agent's prompt, with the agent started last highlighted.
    fn prepare(self, id: i64) {
        self.launch.set(None);
        self.ask(Mode::Prompt(id));
        let last = storage().and_then(|s| s.get_item(AGENT).ok().flatten());
        if let Some(a) = last.and_then(|a| serde_json::from_str(&a).ok()) {
            self.point(Pick::Agent(a));
        }
        self.look_for_agents(id);
    }

    fn look_for_agents(self, id: i64) {
        spawn_local(async move {
            let got = api::launch(id).await;
            if self.mode.get_untracked() != Some(Mode::Prompt(id)) {
                return;
            }
            match got {
                Ok(l) => self.launch.set(Some((id, l))),
                Err(e) => self.complain(e.to_string()),
            }
        });
    }

    fn start(self, id: i64, agent: Agent, text: String) {
        if let (Some(s), Ok(a)) = (storage(), serde_json::to_string(&agent)) {
            let _ = s.set_item(AGENT, &a);
        }
        let place = (self.launch).with_untracked(|l| l.as_ref().map(|(_, l)| l.workspace.clone()));
        let workspace = place.unwrap_or_default();
        let what = format!("{} · {workspace}", agent.words());
        let note = Note::new(icons::WORKING, "prompted", what);
        self.send(id, note, async move {
            let p = Prompt {
                agent,
                workspace,
                text,
            };
            if let Err(e) = api::prompt(id, &p).await {
                // Its workspace may be another by now.
                self.look_for_agents(id);
                return Err(e);
            }
            Ok(Back::No("the agent has its prompt already"))
        });
    }

    fn push(self, id: i64, p: PushRequest) {
        let what = if p.description { "description" } else { "" };
        self.write(id, Note::new(icons::UP, "sent to Jira", what), async move {
            let ops = api::push(id, &p).await?;
            if !p.description || ops.is_empty() {
                return Ok(Back::ops(ops));
            }
            (ops.iter()).for_each(|o| self.track(o.id, id, End::Shown));
            Ok(Back::No("Jira's history has the old text"))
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
        let fields = facts::fields(&d.row).count() > 0;
        if !self.ready_to_write() {
            return;
        }
        match d.projection.as_ref().filter(|p| changes(p)) {
            None if fields => self.push(id, PushRequest::default()),
            None => self.say("no difference"),
            Some(p) if p.unpushed && fields => self.push(id, PushRequest::default()),
            Some(p) if p.unpushed => self.say("the doc isn't pushed yet"),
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
    fn write(self, id: i64, note: Note, f: impl Future<Output = api::Result<Back>> + 'static) {
        self.perform(id, note, None, f);
    }

    /// The same for what the open prompt holds. It stays until that has worked, so a refusal
    /// loses nothing typed.
    pub fn send(self, id: i64, note: Note, f: impl Future<Output = api::Result<Back>> + 'static) {
        if !self.sending.get_untracked() {
            self.sending.set(true);
            let from = (self.mode.get_untracked()).map(|m| (m, self.text.get_untracked()));
            self.perform(id, note, from, f);
        }
    }

    fn perform(
        self,
        id: i64,
        note: Note,
        from: Option<(Mode, String)>,
        f: impl Future<Output = api::Result<Back>> + 'static,
    ) {
        let row = untrack(|| self.row_of(id));
        let note = match row {
            Some(r) => note.on(r.name()),
            None => note,
        };
        spawn_local(async move {
            let got = f.await;
            if let Some((m, text)) = from {
                self.sending.set(false);
                if got.is_ok() {
                    self.used(m, &text);
                }
            }
            let done = matches!(&got, Ok(b) if !matches!(b, Back::Ops(ops) if ops.is_empty()));
            match got {
                Ok(_) if !done => self.show_note(Note::plain("no change").on(note.on)),
                Ok(back) => {
                    if let Back::Ops(ops) = &back {
                        ops.iter().for_each(|op| self.track(*op, id, End::Shown));
                    }
                    self.did(Done {
                        item: id,
                        note,
                        back,
                    });
                }
                Err(e) => self.refused(id, e.to_string()),
            }
            self.refresh();
        });
    }

    /// The text of this prompt has gone where it was meant to. One typed since stays.
    fn used(self, m: Mode, text: &str) {
        if self.mode.get_untracked().as_ref() == Some(&m) {
            if self.text.with_untracked(|t| t == text) {
                self.finish();
            }
        } else if let Some(d) = m.draft() {
            self.drafts.update_value(|all| _ = all.remove(&d));
        }
    }

    fn undo(self) {
        let Some(last) = self.done.try_update(Vec::pop).flatten() else {
            return;
        };
        spawn_local(async move {
            match undo::undo(&last).await {
                Ok(()) => {
                    let text = last.note.text.clone();
                    let note = Note::new(icons::UNDO, "undone", text).on(last.note.on.clone());
                    self.tell(Some(last.item), note, false, false);
                    if !last.back.deletes() {
                        self.expect(last.item, false);
                    }
                }
                Err(e) => self.refused(last.item, e.to_string()),
            }
            self.refresh();
        });
    }

    pub fn copy(self, text: String) {
        let _ = window().navigator().clipboard().write_text(&text);
        self.show_note(Note::new(icons::COPY, "copied", text));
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

    pub fn fold(self, s: Status) {
        self.layout.update(|l| {
            if !l.open.remove(&s) {
                l.open.insert(s);
            }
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

    /// One step out: a filter that hides everything, the second panel, the item, the map, the
    /// filter.
    fn back(self) {
        if untrack(|| self.no_match()) {
            self.clear_filter();
        } else if self.beside.get_untracked().is_some() {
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
            self.clear_filter();
        }
    }

    /// Back to the whole list, on the item that was found, or without one where you were.
    pub fn clear_filter(self) {
        match self.at_now() {
            Some(id) => {
                self.want(id);
                self.set_filter(String::new());
            }
            None => {
                self.set_filter(String::new());
                let lines = self.lines.get_untracked();
                let was = self.before_filter.get_value();
                let there = was.filter(|s| lines.iter().any(|l| l.sel() == Some(*s)));
                self.go(there.or_else(|| groups::step(&lines, None, 0)));
            }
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
            facts::fields(&d.row).count() > 0 || d.projection.as_ref().is_some_and(changes)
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
        let text = match &m {
            Mode::New(s) | Mode::Edit(_, _, s) => s.text(),
            m => (m.draft())
                .and_then(|d| self.drafts.with_value(|all| all.get(&d).cloned()))
                .unwrap_or_default(),
        };
        self.prompt(m, text);
    }

    fn prompt(self, m: Mode, text: String) {
        self.text.set(text);
        let over = matches!(m, Mode::Filter | Mode::Files);
        self.mode.set(Some(m));
        self.warm(|c| c.now);
        dom::focus_prompt(over);
    }

    /// Highlight the first choice that fits.
    fn warm(self, f: impl Fn(&Choice) -> bool) {
        let fits = untrack(|| self.choices()).into_iter().find(f);
        self.hot.set(fits.map(|c| c.pick));
        self.chose();
    }

    /// Highlight a choice without taking it.
    pub fn point(self, pick: Pick) {
        self.hot.set(Some(pick));
        self.chose();
    }

    /// Where the highlight is among these. Tracks.
    pub fn hot_of(self, all: &[Choice]) -> usize {
        self.hot.with(|h| mode::held(all, h.as_ref()))
    }

    pub fn step_choice(self, by: isize) {
        let all = untrack(|| self.choices());
        if all.is_empty() {
            return;
        }
        let at = untrack(|| self.hot_of(&all)) as isize;
        let to = (at + by).rem_euclid(all.len() as isize) as usize;
        self.hot.set(Some(all[to].pick.clone()));
        self.chose();
        dom::reveal(".choice.hot");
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
                found: &self.found.get().1,
                rows: view.as_ref().map_or(&[], |v| &v.rows),
                agents: &(self.launch.get())
                    .filter(|(id, _)| m.item() == Some(*id))
                    .map_or(vec![], |(_, l)| l.agents),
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

    /// Esc in a prompt: the step before, or out.
    pub fn step_out(self) {
        let typed = self.text.get_untracked();
        let Some(m) = self.mode.get_untracked() else {
            return;
        };
        if let Some((m, text)) = m.earlier(&typed) {
            self.said.set(None);
            return self.prompt(m, text);
        }
        match m {
            Mode::Filter => self.clear_filter(),
            Mode::Files => self.review.filter.set(String::new()),
            _ => {}
        }
        self.leave();
    }

    /// Close the prompt, keeping its text for next time.
    pub fn leave(self) {
        let text = self.text.get_untracked();
        match self.mode.get_untracked() {
            Some(Mode::New(s)) => self.unfinished.set_value(s.with(&text).first()),
            Some(m) => {
                if let Some(d) = m.draft() {
                    self.drafts.update_value(|all| _ = all.insert(d, text));
                }
            }
            None => {}
        }
        self.mode.set(None);
        self.focus_back();
    }

    /// The keys go to the page again.
    fn focus_back(self) {
        match untrack(|| self.pr()) {
            Some(_) => crate::review::focus(),
            None => dom::focus_pane(self.pane.get_untracked()),
        }
    }

    /// Close the prompt with its text used.
    pub fn finish(self) {
        self.text.set(String::new());
        self.leave();
    }

    pub fn typed(self, text: String) {
        self.said.set(None);
        // Which agent doesn't depend on what it is told.
        if !matches!(
            self.mode.get_untracked(),
            Some(Mode::Prompt(_) | Mode::Say(..))
        ) {
            self.hot.set(None);
        }
        match self.mode.get_untracked() {
            Some(Mode::Filter) => {
                self.set_filter(text.clone());
                // The best match, not whichever row still happens to match.
                self.go(groups::step(&self.lines.get_untracked(), None, 0));
            }
            Some(Mode::Files) => self.review.filter.set(text.clone()),
            Some(Mode::Assign(_)) => self.look_up(text.clone()),
            _ => {}
        }
        self.text.set(text);
        self.chose();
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
                Ok(p) if still() => self.found.set((q, p)),
                Ok(_) => {}
                Err(e) => self.complain(e.to_string()),
            }
        });
    }

    pub fn choose(self, pick: Pick) {
        // Enter starts it, with the text.
        if let Pick::Agent(_) | Pick::InReview(_) | Pick::Verdict(_) = pick {
            self.point(pick);
            return dom::focus_prompt(false);
        }
        // It stays open until GitHub has taken it.
        if pick == Pick::Resolve {
            return self.submit();
        }
        let Some(m) = self.mode.get_untracked() else {
            return;
        };
        let id = m.item().unwrap_or_default();
        let row = untrack(|| self.row_of(id));
        self.finish();
        match pick {
            Pick::Status(p) => {
                let note = Note::new(icons::phase(p), "status", p.name());
                self.set_field(id, Write::Status(p), note);
            }
            Pick::Assignee(p) => {
                let who = p.as_ref().map_or("Unassigned".into(), |p| p.name.clone());
                let note = Note::new(icons::PERSON, "assignee", who);
                self.set_field(id, Write::Assignee(p), note);
            }
            Pick::Priority(p) => {
                let was = row.and_then(|r| r.priority);
                if was == Some(p) {
                    return self.say("no change");
                }
                let note = Note::new(icons::priority(p), "priority", p.name());
                self.write(id, note, async move {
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
                self.patch(id, Note::new(icons::LOCAL, "open", ""), to(None), to(was));
            }
            Pick::Who(who) => self.ask(Mode::HoldUntil(id, who)),
            Pick::Resume => self.wait(id, None),
            Pick::Until(until) => {
                if let Mode::HoldUntil(_, who) = m {
                    let on = Some(who).filter(|w| !w.is_empty());
                    self.wait(id, Some(Waiting { on, until }));
                }
            }
            Pick::Mark(prs, on) => {
                let n = prs.len().to_string();
                let note = match on {
                    true => Note::new(icons::REVIEW, "ready for approval", n),
                    false => Note::new(icons::FAIL, "not ready for approval", n),
                };
                self.write(id, note, async move {
                    Ok(Back::ops(api::mark(id, &MarkRequest { prs, on }).await?))
                });
            }
            Pick::Draft(prs, on) => {
                let n = prs.len().to_string();
                let note = match on {
                    true => Note::new(icons::FINISH, "draft", n),
                    false => Note::new(icons::PR, "out of draft", n),
                };
                self.write(id, note, async move {
                    Ok(Back::ops(api::draft(id, &MarkRequest { prs, on }).await?))
                });
            }
            Pick::Agent(_) | Pick::InReview(_) | Pick::Verdict(_) | Pick::Resolve => {}
            Pick::Again => {
                if let Some(r) = row {
                    self.retry(&r);
                }
            }
            Pick::Drop => {
                if let Some(r) = row {
                    self.drop_refused(&r);
                }
            }
            Pick::Pr(url) => dom::open_url(&url),
            Pick::Board(slug) => self.navigate(
                &Place {
                    slug,
                    ..Place::default()
                },
                false,
            ),
            Pick::Run(act) => self.run(act, keys::of(act).keys[0]),
        }
    }

    fn set_field(self, id: i64, w: Write, note: Note) {
        self.write(
            id,
            note,
            async move { Ok(Back::ops(api::write(id, &w).await?)) },
        );
    }

    fn patch(self, id: i64, note: Note, to: ItemPatch, back: ItemPatch) {
        self.write(id, note, async move {
            api::patch(id, &to).await?;
            Ok(Back::Patch(back))
        });
    }

    fn wait(self, id: i64, to: Option<Waiting>) {
        let note = match &to {
            Some(Waiting { on, until }) => {
                let what: Vec<&str> = on.iter().chain(until).map(String::as_str).collect();
                Note::new(icons::WAIT, "waits", what.join(" "))
            }
            None => Note::new(icons::START, "waits no longer", ""),
        };
        let was = untrack(|| self.row_of(id)).and_then(|r| r.waiting.clone());
        let set = |w| ItemPatch {
            waiting: Some(w),
            ..Default::default()
        };
        self.patch(id, note, set(to), set(was));
    }

    /// Out of sight until it closes, or back.
    fn hide(self, r: &Row) {
        let was = r.status == Status::Hidden;
        let set = |h| ItemPatch {
            hidden: Some(h),
            ..Default::default()
        };
        let says = if was { "no longer hidden" } else { "hidden" };
        self.patch(
            r.id,
            Note::new(icons::HIDDEN, says, ""),
            set(!was),
            set(was),
        );
    }

    fn close(self, id: i64, outcome: Outcome, to: Option<String>, link: Option<String>) {
        let row = untrack(|| self.row_of(id));
        let hidden = row.as_ref().map(|r| r.status == Status::Hidden);
        let (closed, waiting) = row.map_or((None, None), |r| (r.closed.clone(), r.waiting.clone()));
        let note = Note::new(icons::outcome(outcome), "closed", outcome.name());
        self.write(id, note, async move {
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
                hidden,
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
        let too_long = |n: usize| typed.chars().count() > n;
        match m {
            Mode::Filter => {
                self.mode.set(None);
                self.focus(Pane::List);
            }
            Mode::Files => {
                self.mode.set(None);
                self.focus_back();
            }
            Mode::AnyPr => self.review_any(&typed),
            Mode::Comment(_)
            | Mode::Prompt(_)
            | Mode::Reply(..)
            | Mode::Tell(_)
            | Mode::Link(_)
                if typed.is_empty() => {}
            Mode::Prompt(id) => {
                let all = untrack(|| self.choices());
                match all.get(untrack(|| self.hot_of(&all))).map(|c| &c.pick) {
                    Some(Pick::Agent(a)) if self.ready_to_choose() => {
                        self.start(id, a.clone(), typed);
                    }
                    None => self.look_for_agents(id),
                    _ => {}
                }
            }
            Mode::Say(id, pr, to) => {
                let all = untrack(|| self.choices());
                let pick = all
                    .get(untrack(|| self.hot_of(&all)))
                    .map(|c| c.pick.clone());
                if pick.is_none() || self.ready_to_choose() {
                    self.say_there(id, pr, to, pick, typed);
                }
            }
            Mode::Comment(id) => {
                self.send(id, Note::new(icons::THREAD, "commented", ""), async move {
                    if let Some(op) = api::write(id, &Write::Comment(typed)).await? {
                        self.track(op.id, id, End::Shown);
                    }
                    Ok(Back::No("the comment is on the ticket; delete it there"))
                })
            }
            Mode::Tell(id) => self.send(id, Note::new(icons::ANSWER, "said", &typed), async move {
                api::tell(id, &typed).await?;
                Ok(Back::No("say otherwise with i"))
            }),
            Mode::Reply(id, ask) => {
                let row = untrack(|| self.row_of(id));
                match facts::to_answer(row.as_deref(), ask) {
                    Ok(_) if too_long(ENTRY_MAX) => self.complain("too long"),
                    Ok(_) => self.send(
                        id,
                        Note::new(icons::ANSWER, "answered", &typed),
                        async move {
                            api::answer(ask, &typed).await?;
                            Ok(Back::No("the agent has the answer already"))
                        },
                    ),
                    Err(why) => self.complain(why),
                }
            }
            Mode::Link(id) => match mode::went(&typed, untrack(|| self.site()).as_deref()) {
                Some(url) => self.send(id, Note::new(icons::OUT, "linked", ""), async move {
                    Ok(Back::Link(api::link(id, &url).await?.id))
                }),
                None => self.complain("a URL, or a ticket key"),
            },
            Mode::Ticket(id) => {
                self.finish();
                self.write(
                    id,
                    Note::new(icons::JIRA, "creating a ticket", "…"),
                    async move {
                        if let Some(op) = api::ticket(id).await? {
                            self.track(op.id, id, End::Ticket);
                        }
                        Ok(Back::No("the ticket is in Jira; close it there"))
                    },
                );
            }
            Mode::Went(_, Outcome::HandedOff) if typed.is_empty() => {}
            Mode::Went(id, o) => {
                let site = untrack(|| self.site());
                match (o, mode::went(&typed, site.as_deref())) {
                    (Outcome::HandedOff, _) => {
                        self.finish();
                        self.close(id, o, Some(typed), None);
                    }
                    (_, None) => self.complain("a ticket key or its URL"),
                    (_, url) => {
                        self.finish();
                        self.close(id, o, None, url);
                    }
                }
            }
            Mode::New(s) => {
                let room = Mode::New(s.clone()).room();
                let last = s.at() + 1 >= s.texts().len();
                match (s.at(), typed.as_str()) {
                    (0, "") => {}
                    (_, "") if last => self.create(s.with("")),
                    (_, "") => self.ask(Mode::New(s.with(""))),
                    (_, t) if mode::http(t).is_none() && room.is_some_and(too_long) => {
                        self.complain("too long");
                    }
                    (_, t) => self.ask(Mode::New(s.with(t).next())),
                }
            }
            Mode::Edit(_, _, s) if s.at() == 0 && typed.is_empty() => {}
            Mode::Edit(id, was, s) if s.at() == 0 => {
                self.ask(Mode::Edit(id, was, s.with(&typed).next()));
            }
            Mode::Edit(_, was, _) if too_long(BRIEF_MAX.max(was[1].chars().count())) => {
                self.complain("too long");
            }
            Mode::Edit(id, was, s) => self.edit(id, was, s, typed),
            m => {
                let all = untrack(|| self.choices());
                let hot = all.get(untrack(|| self.hot_of(&all)));
                match hot.map(|c| c.pick.clone()) {
                    Some(pick) if self.ready_to_choose() => self.choose(pick),
                    None if matches!(m, Mode::HoldUntil(..)) => {
                        self.complain("a date: 12-28, mon, tomorrow or +3");
                    }
                    _ => {}
                }
            }
        }
    }

    fn edit(self, id: i64, was: [String; 2], s: Steps, brief: String) {
        let Some(r) = untrack(|| self.row_of(id)) else {
            return self.complain("the item is gone; not saved");
        };
        let now = [r.title.clone(), r.brief.clone()];
        if now != was {
            let text = self.text.get_untracked();
            self.prompt(Mode::Edit(id, now, s), text);
            return self.complain("someone changed it meanwhile; ⏎ again replaces that");
        }
        let title = s.texts()[0].clone();
        let [was_title, was_brief] = was;
        let changed = |to: &String, was: &String| (to != was).then(|| to.clone());
        let to = ItemPatch {
            base_rev: Some(r.rev),
            title: changed(&title, &was_title),
            brief: changed(&brief, &was_brief),
            ..Default::default()
        };
        if to.title.is_none() && to.brief.is_none() {
            self.finish();
            return self.say("no change");
        }
        let long = to.brief.is_some() && was_brief.chars().count() > BRIEF_MAX;
        let back = if long {
            Back::No("the old brief is over the limit; `brd log` has it")
        } else {
            Back::Patch(ItemPatch {
                title: changed(&was_title, &title),
                brief: changed(&was_brief, &brief),
                ..Default::default()
            })
        };
        self.send(id, Note::new(icons::FINISH, "edited", ""), async move {
            api::patch(id, &to).await?;
            Ok(back)
        });
    }

    fn create(self, s: Steps) {
        if self.sending.get_untracked() {
            return;
        }
        self.sending.set(true);
        let slug = self.slug();
        let from = self.mode.get_untracked();
        spawn_local(async move {
            let got = api::create(&slug, &mode::new_item(&s)).await;
            self.sending.set(false);
            match got {
                Ok(row) => {
                    if self.mode.get_untracked() == from {
                        self.finish();
                    }
                    self.unfinished.set_value(Steps::default());
                    self.did(Done {
                        item: row.id,
                        note: Note::new(icons::PLUS, "new", &row.title),
                        back: Back::Patch(ItemPatch {
                            deleted: Some(true),
                            ..Default::default()
                        }),
                    });
                    self.expect(row.id, true);
                }
                Err(e) => self.complain(e.to_string()),
            }
            self.refresh();
        });
    }
}

/// The description differs by more than a round trip through Jira does.
pub fn changes(p: &Projection) -> bool {
    derive::hash(&p.have) != derive::hash(&p.want)
}
