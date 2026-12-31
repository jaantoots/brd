//! What the command line is asking, and the answers it offers.

use brd_model::review::{Check, Lines, Verdict};
use brd_model::*;

use crate::icons::{self, Icon};
use crate::keys::{Act, KEYS};
use crate::{marks, time};

/// Texts asked one after another. Going back a step keeps them all.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Steps {
    texts: Vec<String>,
    at: usize,
}

impl Steps {
    pub fn of(texts: impl IntoIterator<Item = String>) -> Self {
        Self {
            texts: texts.into_iter().collect(),
            at: 0,
        }
    }
    pub fn at(&self) -> usize {
        self.at
    }
    /// The text of this step.
    pub fn text(&self) -> String {
        self.texts.get(self.at).cloned().unwrap_or_default()
    }
    /// What this step doesn't ask, in order.
    pub fn others(&self) -> impl Iterator<Item = &String> {
        (self.texts.iter().enumerate())
            .filter(|(i, _)| *i != self.at)
            .map(|(_, t)| t)
    }
    pub fn texts(&self) -> &[String] {
        &self.texts
    }
    /// With this step's text as typed; an empty one goes, except the first.
    pub fn with(mut self, typed: &str) -> Self {
        match (self.texts.get_mut(self.at), typed.trim()) {
            (Some(_), "") if self.at > 0 => _ = self.texts.remove(self.at),
            (Some(t), typed) => *t = typed.into(),
            (None, "") => {}
            (None, typed) => self.texts.push(typed.into()),
        }
        self
    }
    pub fn next(self) -> Self {
        Self {
            at: self.at + 1,
            ..self
        }
    }
    pub fn back(self) -> Option<Self> {
        Some(Self {
            at: self.at.checked_sub(1)?,
            ..self
        })
    }
    pub fn first(self) -> Self {
        Self { at: 0, ..self }
    }
}

/// A new item from its steps: the title, then links and lines of the brief in any order.
pub fn new_item(s: &Steps) -> NewItem {
    let (links, brief): (Vec<_>, Vec<_>) =
        (s.texts.iter().skip(1).cloned()).partition(|t| http(t).is_some());
    let brief = brief.join("\n");
    NewItem {
        title: s.texts.first().cloned().unwrap_or_default(),
        brief: Some(brief).filter(|b| !b.is_empty()),
        links,
    }
}

/// What is said on GitHub, about an item's PR.
#[derive(Debug, Clone, PartialEq)]
pub enum To {
    Pr,
    /// On lines; with how many comments a review of yours is begun.
    Lines(Lines, Option<u32>),
    /// To a thread, with how it begins.
    Thread(String, String),
    /// Resolve a thread, or open it again.
    Resolve(String, bool, String),
    /// A verdict at this head. Your own PR takes only a comment.
    Verdict {
        head: String,
        mine: bool,
        pending: Option<u32>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Mode {
    Filter,
    /// Of the PR under review.
    Files,
    /// Any PR, to review it.
    AnyPr,
    /// Which failed check.
    Checks(Vec<Check>),
    Command,
    Board,
    Status(i64),
    Priority(i64),
    Assign(i64),
    Comment(i64),
    /// To a new agent.
    Prompt(i64),
    /// On an item, to one of its questions.
    Reply(i64, i64),
    /// To the agent on an item, or the next one.
    Tell(i64),
    HoldOn(i64),
    HoldUntil(i64, String),
    Outcome(i64),
    /// Where the work went, for the outcomes that must say.
    Went(i64, Outcome),
    /// A new ticket can't be taken back, so it is shown first.
    Ticket(i64),
    /// Which PRs are ready for approval, or no longer.
    Mark(i64),
    /// Which PRs are drafts, or no longer.
    Draft(i64),
    /// It costs some dollars, so a stray key doesn't start it.
    Judge(i64),
    /// The refused write, once more or not at all.
    Retry(i64),
    /// Which of its open PRs.
    Prs(i64),
    Link(i64),
    /// On an item, about one of its PRs.
    Say(i64, PrId, To),
    New(Steps),
    /// Title, then brief, with what they were.
    Edit(i64, [String; 2], Steps),
}

impl Mode {
    /// Letters are typed rather than chosen.
    pub fn typed(&self) -> bool {
        !matches!(
            self,
            Self::Board
                | Self::Status(_)
                | Self::Priority(_)
                | Self::Outcome(_)
                | Self::Ticket(_)
                | Self::Judge(_)
                | Self::Retry(_)
                | Self::Mark(_)
                | Self::Draft(_)
                | Self::Prs(_)
                | Self::Checks(_)
                | Self::Say(_, _, To::Resolve(..))
        )
    }

    /// Its choices go to Jira or GitHub, so a key only points at one and Enter writes it.
    pub fn writes(&self) -> bool {
        matches!(
            self,
            Self::Status(_) | Self::Priority(_) | Self::Assign(_) | Self::Mark(_) | Self::Draft(_)
        )
    }

    /// Its text can have line breaks.
    pub fn lines(&self) -> bool {
        matches!(
            self,
            Self::Comment(_) | Self::Prompt(_) | Self::Tell(_) | Self::Say(..)
        ) || matches!(self, Self::Edit(_, _, s) if s.at == 1)
    }

    /// The item it is about; the prompt stays on it wherever the cursor goes.
    pub fn item(&self) -> Option<i64> {
        match self {
            Self::Status(id)
            | Self::Priority(id)
            | Self::Assign(id)
            | Self::Comment(id)
            | Self::Prompt(id)
            | Self::Reply(id, _)
            | Self::Tell(id)
            | Self::HoldOn(id)
            | Self::HoldUntil(id, _)
            | Self::Outcome(id)
            | Self::Went(id, _)
            | Self::Ticket(id)
            | Self::Judge(id)
            | Self::Retry(id)
            | Self::Mark(id)
            | Self::Draft(id)
            | Self::Prs(id)
            | Self::Link(id)
            | Self::Edit(id, ..) => Some(*id),
            // A PR can be on no board.
            Self::Say(id, ..) => Some(*id).filter(|id| *id > 0),
            Self::Filter
            | Self::Files
            | Self::AnyPr
            | Self::Checks(_)
            | Self::Command
            | Self::Board
            | Self::New(_) => None,
        }
    }

    /// Text worth keeping when Esc leaves the prompt, by what it is for.
    pub fn draft(&self) -> Option<String> {
        match self {
            Self::Comment(id) => Some(format!("comment {id}")),
            Self::Prompt(id) => Some(format!("prompt {id}")),
            Self::Reply(_, ask) => Some(format!("reply {ask}")),
            Self::Tell(id) => Some(format!("tell {id}")),
            Self::Say(_, pr, to) => Some(match to {
                To::Thread(id, _) => format!("thread {id}"),
                // The lines chosen can move; the words are for the same thing.
                To::Lines(..) => format!("lines {}", pr.key()),
                To::Verdict { .. } => format!("verdict {}", pr.key()),
                To::Pr => format!("say {}", pr.key()),
                To::Resolve(..) => return None,
            }),
            _ => None,
        }
    }

    /// The step before this one and its text, given what is typed here.
    pub fn earlier(&self, typed: &str) -> Option<(Self, String)> {
        let step = |s: &Steps| {
            let s = s.clone().with(typed).back()?;
            let text = s.text();
            Some((s, text))
        };
        match self {
            Self::New(s) => step(s).map(|(s, t)| (Self::New(s), t)),
            Self::Edit(id, was, s) => {
                // An emptied brief is an answer too, so the step stays.
                let mut s = s.clone();
                if let Some(t) = s.texts.get_mut(s.at) {
                    *t = typed.into();
                }
                let s = s.back()?;
                let text = s.text();
                Some((Self::Edit(*id, was.clone(), s), text))
            }
            Self::HoldUntil(id, who) => Some((Self::HoldOn(*id), who.clone())),
            Self::Went(id, _) => Some((Self::Outcome(*id), String::new())),
            _ => None,
        }
    }

    /// How many characters it takes, where that is limited.
    pub fn room(&self) -> Option<usize> {
        match self {
            Self::Reply(..) => Some(ENTRY_MAX),
            Self::Edit(_, _, s) => (s.at == 1).then_some(BRIEF_MAX),
            Self::New(s) if s.at > 0 => {
                let brief = (s.others().skip(1)).filter(|t| http(t).is_none());
                Some(BRIEF_MAX.saturating_sub(brief.map(|t| t.chars().count() + 1).sum()))
            }
            _ => None,
        }
    }

    pub fn icon(&self) -> Icon {
        match self {
            Self::Filter | Self::Files => icons::FIND,
            Self::AnyPr => icons::CODE,
            Self::Checks(_) => icons::FAIL,
            Self::Command => icons::WORKING,
            Self::Board => icons::BOARD,
            Self::Status(_) => icons::PROGRESS,
            Self::Priority(_) => icons::HIGH,
            Self::Assign(_) => icons::PERSON,
            Self::Comment(_) => icons::THREAD,
            Self::Prompt(_) => icons::WORKING,
            Self::Reply(..) | Self::Tell(_) => icons::ANSWER,
            Self::HoldOn(_) | Self::HoldUntil(..) => icons::WAIT,
            Self::Outcome(_) | Self::Went(..) => icons::CLOSE_OUT,
            Self::Ticket(_) => icons::JIRA,
            Self::Judge(_) => icons::JUDGE,
            Self::Retry(_) => icons::RETRY,
            Self::Mark(_) => icons::REVIEW,
            Self::Draft(_) => icons::FINISH,
            Self::Prs(_) => icons::PR,
            Self::Link(_) => icons::OUT,
            Self::Say(_, _, To::Resolve(..)) => icons::PASS,
            Self::Say(_, _, To::Verdict { .. }) => icons::REVIEW_PR,
            Self::Say(..) => icons::THREAD,
            Self::New(_) => icons::PLUS,
            Self::Edit(..) => icons::FINISH,
        }
    }

    /// What is asked, in the empty prompt.
    pub fn asks(&self) -> String {
        match self {
            Self::Filter => "words, status:review, is:ci-failing, who:name, repo:name".into(),
            Self::Files => "files: words, *.ts, is:todo, is:generated, !test".into(),
            Self::AnyPr => "review a PR: its URL, owner/repo#n or repo#n".into(),
            Self::Checks(_) => "open which".into(),
            Self::Command => "command".into(),
            Self::Board => "board".into(),
            Self::Status(_) => "status".into(),
            Self::Priority(_) => "priority".into(),
            Self::Assign(_) => "assign to".into(),
            Self::Comment(_) => "comment, as markdown; shift ⏎ for a new line".into(),
            Self::Prompt(_) => "prompt a new agent; tab chooses which".into(),
            Self::Reply(..) => "answer".into(),
            Self::Tell(_) => "tell the agent on it, or the next one".into(),
            Self::HoldOn(_) => "waiting on whom, or what".into(),
            Self::HoldUntil(..) => "until: 12-28, mon, +3 or nothing".into(),
            Self::Outcome(_) => "closed as".into(),
            Self::Went(_, Outcome::HandedOff) => "to whom".into(),
            Self::Went(..) => "ticket key or URL".into(),
            Self::Ticket(_) => "⏎ creates this ticket".into(),
            Self::Judge(_) => "⏎ has it judged; tab chooses by which".into(),
            Self::Retry(_) => String::new(),
            Self::Mark(_) => "ready for approval; its agent is told".into(),
            Self::Draft(_) => "draft or not".into(),
            Self::Prs(_) => "open which".into(),
            Self::Link(_) => "link: a URL, or a ticket key".into(),
            Self::Say(_, pr, to) => match to {
                To::Pr => format!("comment on {}", pr.short()),
                To::Lines(l, _) if l.from == l.to => format!("comment on line {}", l.to),
                To::Lines(l, _) => format!("comment on lines {} to {}", l.from, l.to),
                To::Thread(_, gist) => format!("answer {gist}"),
                To::Resolve(_, _, gist) => gist.clone(),
                To::Verdict { .. } => format!("review of {}", pr.short()),
            },
            Self::New(s) | Self::Edit(_, _, s) if s.at == 0 => "title".into(),
            Self::New(_) => "a link, or what happens in a line or two; ⏎ to add it".into(),
            Self::Edit(..) => "what happens, in a line or two".into(),
        }
    }
}

/// Where the highlight is: on the choice you put it on, wherever that has moved to, else on the
/// first.
pub fn held(all: &[Choice], hot: Option<&Pick>) -> usize {
    (all.iter().position(|c| Some(&c.pick) == hot)).unwrap_or(0)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pick {
    Status(Phase),
    Priority(Priority),
    Assignee(Option<Person>),
    Outcome(Outcome),
    Reopen,
    /// Who or what, from those already waited on.
    Who(String),
    Until(Option<String>),
    Resume,
    Board(String),
    /// A PR or a check, by its address.
    Pr(String),
    Again,
    Drop,
    /// PRs by key, and whether they are ready.
    Mark(Vec<String>, bool),
    /// PRs by key, and whether they are drafts.
    Draft(Vec<String>, bool),
    Agent(Agent),
    Judge(Reviewer),
    /// Whether a comment waits for the rest of your review.
    InReview(bool),
    Verdict(Verdict),
    Resolve,
    Run(Act),
}

/// One answer: its key, its sign, its words.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub key: String,
    pub icon: Option<Icon>,
    pub text: String,
    pub note: String,
    /// What it is now.
    pub now: bool,
    /// Applies to the row under the cursor.
    pub on: bool,
    pub pick: Pick,
}

impl Choice {
    fn new(
        key: impl Into<String>,
        icon: Option<Icon>,
        text: impl Into<String>,
        pick: Pick,
    ) -> Self {
        Self {
            key: key.into(),
            icon,
            text: text.into(),
            note: String::new(),
            now: false,
            on: true,
            pick,
        }
    }
    fn now(self, now: bool) -> Self {
        Self { now, ..self }
    }
}

/// The key of the choice at `i`.
fn digit(i: usize) -> String {
    if i < 9 {
        (i + 1).to_string()
    } else {
        String::new()
    }
}

/// An item's open PRs, by stack.
pub fn open_prs(r: &Row) -> Vec<&RowPr> {
    marks::stacks(r).into_iter().flatten().flatten().collect()
}

/// What the choices are drawn from.
pub struct Known<'a> {
    pub row: Option<&'a Row>,
    pub people: &'a [Person],
    pub found: &'a [Person],
    pub rows: &'a [std::sync::Arc<Row>],
    pub agents: &'a [Agent],
    pub boards: &'a [BoardSummary],
    pub slug: &'a str,
    pub text: &'a str,
    pub now: f64,
}

/// What can be said of PRs: of all of the first at once or of each, and of each of the others the
/// opposite.
fn of_prs(
    first: Vec<&RowPr>,
    to: (Icon, bool),
    others: Vec<&RowPr>,
    back: (Icon, bool),
    pick: fn(Vec<String>, bool) -> Pick,
) -> Vec<Choice> {
    let keys = |all: &[&RowPr]| all.iter().map(|p| p.pr.id().key()).collect();
    let mut out = vec![];
    if first.len() > 1 {
        let text = format!("all {}", first.len());
        out.push((to.0, text, String::new(), pick(keys(&first), to.1)));
    }
    for (all, (icon, on)) in [(first, to), (others, back)] {
        out.extend(all.into_iter().map(|p| {
            let title = p.pr.bare_title().into();
            (icon, p.pr.id().short(), title, pick(keys(&[p]), on))
        }));
    }
    (out.into_iter().enumerate())
        .map(|(i, (icon, text, note, pick))| Choice {
            note,
            ..Choice::new(digit(i), Some(icon), text, pick)
        })
        .collect()
}

pub fn choices(m: &Mode, k: &Known) -> Vec<Choice> {
    let typed = k.text.trim().to_lowercase();
    match m {
        Mode::Status(_) => ["t", "p", "r", "d", "w"]
            .into_iter()
            .zip([
                Phase::Todo,
                Phase::Progress,
                Phase::Review,
                Phase::Done,
                Phase::Wont,
            ])
            .map(|(key, p)| {
                Choice::new(key, Some(icons::phase(p)), p.name(), Pick::Status(p))
                    .now(k.row.and_then(|r| r.phase) == Some(p))
            })
            .collect(),
        Mode::Priority(_) => (Priority::ALL.into_iter().enumerate())
            .map(|(i, p)| {
                let key = (i + 1).to_string();
                Choice::new(key, Some(icons::priority(p)), p.name(), Pick::Priority(p))
                    .now(k.row.and_then(|r| r.priority) == Some(p))
            })
            .collect(),
        Mode::Outcome(_) => {
            let mut out: Vec<Choice> = (["f", "r", "a", "h", "n", "w"].into_iter())
                .zip(Outcome::ALL)
                .map(|(key, o)| {
                    Choice::new(key, Some(icons::outcome(o)), o.name(), Pick::Outcome(o))
                        .now(k.row.and_then(|r| r.closed.as_ref()).map(|c| c.outcome) == Some(o))
                })
                .collect();
            if k.row.is_some_and(|r| r.closed.is_some()) {
                out.push(Choice::new("o", Some(icons::UNDO), "Reopen", Pick::Reopen));
            }
            out
        }
        Mode::Board => (k.boards.iter().enumerate())
            .map(|(i, b)| {
                let pick = Pick::Board(b.board.slug.clone());
                Choice {
                    note: match b.questions {
                        0 => String::new(),
                        n => n.to_string(),
                    },
                    ..Choice::new(digit(i), None, &b.board.name, pick).now(b.board.slug == k.slug)
                }
            })
            .collect(),
        Mode::Mark(_) => {
            let (can, ready) = k.row.map(crate::facts::markable).unwrap_or_default();
            let to = (icons::REVIEW, true);
            of_prs(can, to, ready, (icons::FAIL, false), Pick::Mark)
        }
        Mode::Draft(_) => {
            let (drafts, open) = k.row.map(crate::facts::draftable).unwrap_or_default();
            let to = (icons::PR, false);
            of_prs(drafts, to, open, (icons::FINISH, true), Pick::Draft)
        }
        Mode::Prompt(_) => (k.agents.iter())
            .map(|a| Choice {
                note: a.account.clone().unwrap_or_default(),
                ..Choice::new("", None, &a.kind, Pick::Agent(a.clone()))
            })
            .collect(),
        // Without a key, as a stray one would start it.
        Mode::Judge(_) => (Reviewer::ALL.into_iter())
            .map(|r| Choice {
                note: r.model().into(),
                ..Choice::new("", None, r.name(), Pick::Judge(r))
            })
            .collect(),
        Mode::Say(_, _, to) => match to {
            To::Pr | To::Thread(..) => vec![],
            // With a review begun, GitHub takes them only as part of it.
            To::Lines(_, Some(_)) => vec![Choice::new(
                "",
                Some(icons::REVIEW_PR),
                "Add to your review",
                Pick::InReview(true),
            )],
            To::Lines(_, None) => vec![
                Choice::new("", Some(icons::UP), "Comment now", Pick::InReview(false)),
                Choice::new(
                    "",
                    Some(icons::REVIEW_PR),
                    "Begin a review",
                    Pick::InReview(true),
                ),
            ],
            To::Resolve(_, on, _) => {
                let (icon, says) = match on {
                    true => (icons::PASS, "Resolve"),
                    false => (icons::UNDO, "Open again"),
                };
                vec![Choice::new("x", Some(icon), says, Pick::Resolve)]
            }
            To::Verdict { mine, .. } => [
                (icons::THREAD, "Comment", Verdict::Comment),
                (icons::APPROVED, "Approve", Verdict::Approve),
                (icons::CHANGES, "Request changes", Verdict::Changes),
            ]
            .into_iter()
            .filter(|(_, _, v)| !mine || *v == Verdict::Comment)
            .map(|(i, says, v)| Choice::new("", Some(i), says, Pick::Verdict(v)))
            .collect(),
        },
        Mode::Checks(all) => (all.iter().enumerate())
            .map(|(i, c)| {
                let pick = Pick::Pr(c.url.clone());
                Choice::new(digit(i), Some(icons::FAIL), &c.name, pick)
            })
            .collect(),
        Mode::Retry(_) => vec![
            Choice::new("r", Some(icons::RETRY), "Try again", Pick::Again),
            Choice::new("d", Some(icons::FAIL), "Drop it", Pick::Drop),
        ],
        Mode::Prs(_) => (k.row.into_iter().flat_map(open_prs).enumerate())
            .map(|(i, p)| Choice {
                note: p.pr.bare_title().into(),
                ..Choice::new(
                    digit(i),
                    Some(p.is.first().map_or(icons::PR, |i| icons::fact(*i))),
                    p.pr.id().short(),
                    Pick::Pr(p.pr.url.clone()),
                )
            })
            .collect(),
        Mode::Assign(_) => {
            let now = k.row.and_then(|r| r.assignee.as_ref());
            let mut people: Vec<&Person> = (k.people.iter().chain(k.found))
                .filter(|p| p.name.to_lowercase().contains(&typed))
                .collect();
            let mut seen = std::collections::HashSet::new();
            people.retain(|p| seen.insert(&p.id));
            let mut out: Vec<Choice> = (people.into_iter().enumerate())
                .map(|(i, p)| {
                    // No name has a digit in it, so digits can choose while letters search.
                    let pick = Pick::Assignee(Some(p.clone()));
                    Choice::new(digit(i), Some(icons::PERSON), &p.name, pick)
                        .now(now.is_some_and(|n| n.id == p.id))
                })
                .collect();
            if "unassigned".contains(&typed) {
                out.push(
                    Choice::new(
                        "0",
                        Some(icons::NOTHING),
                        "Unassigned",
                        Pick::Assignee(None),
                    )
                    .now(now.is_none()),
                );
            }
            out
        }
        Mode::HoldOn(_) => {
            // What is typed comes first, then those it could be short for.
            let raw = k.text.trim().to_string();
            let mut who: Vec<String> = Some(raw).into_iter().filter(|t| !t.is_empty()).collect();
            let waited = (k.rows.iter())
                .filter_map(|r| r.waiting.as_ref()?.on.clone())
                .chain(k.people.iter().skip(1).map(|p| p.name.clone()));
            for w in waited.filter(|w| w.to_lowercase().contains(&typed)) {
                if !who.contains(&w) && who.len() < 8 {
                    who.push(w);
                }
            }
            let mut out: Vec<Choice> = (who.into_iter())
                .map(|w| Choice::new("", Some(icons::PERSON), &w, Pick::Who(w.clone())))
                .collect();
            if k.row.is_some_and(|r| r.waiting.is_some()) {
                out.push(Choice::new(
                    "",
                    Some(icons::START),
                    "Stop waiting",
                    Pick::Resume,
                ));
            }
            out
        }
        Mode::HoldUntil(..) => {
            let named = [
                ("No date", ""),
                ("Tomorrow", "tomorrow"),
                ("Monday", "mon"),
                ("In a week", "+7"),
            ];
            let date = time::until(k.now, k.text);
            let exact = date.map(|d| (d.clone(), Some(d)));
            let named = (named.into_iter())
                .filter(|(w, _)| w.to_lowercase().contains(&typed))
                .map(|(w, date)| (w.to_string(), time::until(k.now, date)));
            (exact.into_iter().chain(named))
                .map(|(words, date)| Choice {
                    note: date.clone().filter(|d| *d != words).unwrap_or_default(),
                    ..Choice::new("", Some(icons::CLOCK), words, Pick::Until(date))
                })
                .collect()
        }
        Mode::Command => {
            let mut out: Vec<(usize, Choice)> = KEYS
                .iter()
                .filter(|key| !matches!(key.act, Act::Choose | Act::Go | Act::Command))
                .filter_map(|key| {
                    let rank = if key.name.starts_with(&typed) {
                        0
                    } else if key.name.contains(&typed) {
                        1
                    } else if key.words.to_lowercase().contains(&typed) {
                        2
                    } else {
                        return None;
                    };
                    let shown = crate::keys::shown(key.keys[0]);
                    let choice = Choice {
                        note: key.words.into(),
                        ..Choice::new(shown, None, key.name, Pick::Run(key.act))
                    };
                    Some((rank, choice))
                })
                .collect();
            out.sort_by_key(|(rank, _)| *rank);
            out.into_iter().map(|(_, c)| c).collect()
        }
        _ => vec![],
    }
}

/// A ticket key or link, as a link.
pub fn went(text: &str, site: Option<&str>) -> Option<String> {
    let t = text.trim();
    let key = t.to_uppercase();
    match site {
        Some(site) if is_ticket_key(&key) => Some(format!("https://{site}/browse/{key}")),
        _ => http(t).map(str::to_string),
    }
}

/// The text when it is a web address and nothing else.
pub fn http(t: &str) -> Option<&str> {
    let ok = url::Url::parse(t).is_ok_and(|u| matches!(u.scheme(), "http" | "https"));
    (ok && !t.contains(char::is_whitespace)).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::tests::row;

    fn known<'a>(row: Option<&'a Row>, people: &'a [Person], text: &'a str) -> Known<'a> {
        Known {
            row,
            people,
            found: people,
            rows: &[],
            agents: &[],
            boards: &[],
            slug: "",
            text,
            now: time::parse("2026-12-23").unwrap(),
        }
    }

    #[test]
    fn choices_have_their_own_keys() {
        let mut r = row(1);
        r.closed = Some(Closed {
            outcome: Outcome::Fixed,
            to: None,
            at: None,
        });
        for m in [
            Mode::Status(1),
            Mode::Priority(1),
            Mode::Outcome(1),
            Mode::Retry(1),
        ] {
            let all = choices(&m, &known(Some(&r), &[], ""));
            let keys: std::collections::HashSet<_> = all.iter().map(|c| &c.key).collect();
            assert_eq!(keys.len(), all.len(), "{m:?}");
        }
    }

    #[test]
    fn people_are_listed_once_and_searched_by_name() {
        let p = |id: &str, name: &str| Person {
            id: id.into(),
            name: name.into(),
        };
        let people = [p("1", "Ada Byron"), p("2", "Bo Ek")];
        let names = |text| -> Vec<String> {
            (choices(&Mode::Assign(1), &known(None, &people, text)).into_iter())
                .map(|c| c.text)
                .collect()
        };
        assert_eq!(names(""), ["Ada Byron", "Bo Ek", "Unassigned"]);
        assert_eq!(names("ek"), ["Bo Ek"]);
        assert_eq!(names("una"), ["Unassigned"]);
    }

    #[test]
    fn what_is_typed_is_the_first_answer() {
        let people = [("1", "Me"), ("2", "Annika Tamm")].map(|(id, name)| Person {
            id: id.into(),
            name: name.into(),
        });
        let first = |m: &Mode, text| choices(m, &known(None, &people, text)).remove(0).pick;
        assert_eq!(first(&Mode::HoldOn(1), "Ann"), Pick::Who("Ann".into()));
        assert_eq!(first(&Mode::HoldOn(1), ""), Pick::Who("Annika Tamm".into()));
        let until = Mode::HoldUntil(1, "Ann".into());
        assert_eq!(first(&until, ""), Pick::Until(None));
        assert_eq!(first(&until, "+2"), Pick::Until(Some("2026-12-25".into())));
        assert!(choices(&until, &known(None, &[], "someday")).is_empty());
    }

    #[test]
    fn the_highlight_stays_on_its_choice() {
        let p = |id: &str, name: &str| Person {
            id: id.into(),
            name: name.into(),
        };
        let list = |people: &[Person]| choices(&Mode::Assign(1), &known(None, people, ""));
        let before = list(&[p("1", "Ada"), p("2", "Bo")]);
        let hot = before[1].pick.clone();
        assert_eq!(held(&before, Some(&hot)), 1);
        let after = list(&[p("1", "Ada"), p("3", "Al"), p("2", "Bo")]);
        assert_eq!(after[held(&after, Some(&hot))].text, "Bo");
        // Gone: the first, as with nothing highlighted yet.
        assert_eq!(held(&list(&[p("1", "Ada")]), Some(&hot)), 0);
        assert_eq!(held(&after, None), 0);
    }

    #[test]
    fn going_back_a_step_loses_nothing() {
        // Title, a link, and a brief half typed.
        let s = Steps::default().with("It broke").next();
        let s = s.with("https://a.b/c").next();
        let (m, text) = Mode::New(s).earlier("in the EU").unwrap();
        assert_eq!(text, "https://a.b/c");
        let (m, text) = m.earlier(&text).unwrap();
        assert_eq!(text, "It broke");
        assert_eq!(m.earlier(&text), None);
        let Mode::New(s) = m else { panic!("{m:?}") };
        let s = s.with("It broke twice").next().next();
        assert_eq!(s.text(), "in the EU");
        let item = new_item(&s.next().with("since noon"));
        assert_eq!(item.title, "It broke twice");
        assert_eq!(item.brief.as_deref(), Some("in the EU\nsince noon"));
        assert_eq!(item.links, ["https://a.b/c"]);
    }

    #[test]
    fn an_emptied_step_goes_but_an_edited_brief_can_be_emptied() {
        let s = Steps::of(["t", "x", "y"].map(String::from)).next();
        assert_eq!(s.with("").texts(), ["t", "y"]);
        let s = Steps::of(["t", "b"].map(String::from)).next();
        let edit = Mode::Edit(1, ["t".into(), "b".into()], s);
        let Some((Mode::Edit(_, _, s), _)) = edit.earlier("") else {
            panic!("no step back")
        };
        assert_eq!(s.texts(), ["t", ""]);
    }

    #[test]
    fn room_left_counts_the_whole_brief() {
        let s = Steps::of(["t", "https://a.b", "12345"].map(String::from));
        let at = |n| (0..n).fold(s.clone(), |s, _| s.next());
        assert_eq!(Mode::New(at(0)).room(), None);
        assert_eq!(Mode::New(at(2)).room(), Some(BRIEF_MAX));
        assert_eq!(Mode::New(at(3)).room(), Some(BRIEF_MAX - 6));
    }

    #[test]
    fn marking_offers_all_that_can_be_and_taking_back_one_by_one() {
        use crate::marks::tests::pr;
        let mut r = row(1);
        r.prs = (1..=5).map(|n| pr("a", n, None)).collect();
        for p in &mut r.prs[..3] {
            p.mark = Some(Write::Draft(false));
        }
        r.prs[2].is = vec![Is::Ready];
        let all = choices(&Mode::Mark(1), &known(Some(&r), &[], ""));
        let key = |n: u64| format!("pr:o/a#{n}");
        let picks: Vec<Pick> = all.into_iter().map(|c| c.pick).collect();
        assert_eq!(
            picks,
            [
                Pick::Mark(vec![key(1), key(2)], true),
                Pick::Mark(vec![key(1)], true),
                Pick::Mark(vec![key(2)], true),
                Pick::Mark(vec![key(3)], false),
            ]
        );
    }

    #[test]
    fn your_drafts_can_leave_and_your_open_prs_go_back() {
        use crate::marks::tests::pr;
        let mut r = row(1);
        r.prs = (1..=4).map(|n| pr("a", n, None)).collect();
        for p in &mut r.prs[..3] {
            p.mine = true;
        }
        r.prs[1].pr.state = PrState::Draft;
        r.prs[2].pr.state = PrState::Merged;
        let all = choices(&Mode::Draft(1), &known(Some(&r), &[], ""));
        let picks: Vec<Pick> = all.into_iter().map(|c| c.pick).collect();
        assert_eq!(
            picks,
            [
                Pick::Draft(vec!["pr:o/a#2".into()], false),
                Pick::Draft(vec!["pr:o/a#1".into()], true),
            ]
        );
    }

    #[test]
    fn commands_match_names_before_words() {
        let all = choices(&Mode::Command, &known(None, &[], "st"));
        assert_eq!(all[0].text, "status");
    }

    #[test]
    fn where_work_went() {
        let site = Some("x.atlassian.net");
        assert_eq!(
            went(" pa-12 ", site).as_deref(),
            Some("https://x.atlassian.net/browse/PA-12")
        );
        assert_eq!(went("PA-12", None), None);
        assert_eq!(
            went("https://a.b/c", None).as_deref(),
            Some("https://a.b/c")
        );
        assert_eq!(went("javascript:alert(1)", site), None);
        assert_eq!(http("see https://a.b"), None);
    }
}
