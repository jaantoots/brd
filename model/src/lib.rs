//! Shapes shared by the store, server, CLI and web UI, and the rules that say whose turn an item
//! is (see DESIGN.md).

pub mod derive;
mod link;
mod remote;

pub use link::*;
pub use remote::*;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Longest brief a new edit may leave on an item.
pub const BRIEF_MAX: usize = 280;
/// Longest occurrence, question or answer.
pub const ENTRY_MAX: usize = 280;
/// A claim not renewed for this long is stale.
pub const CLAIM_MINUTES: i64 = 30;

// ---- boards ----

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Board {
    pub id: i64,
    pub rev: i64,
    pub slug: String,
    pub name: String,
    pub sources: Sources,
    pub archived: bool,
    pub updated_at: String,
}

/// Where a board's items come from. All empty: a local board.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Sources {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub docs: Option<DocsSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jira: Option<JiraSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub github: Option<GithubSource>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exec: Vec<ExecSource>,
}

impl Sources {
    /// Items come from the sources, rather than only being enriched by them.
    pub fn synced(&self) -> bool {
        self.docs.is_some() || self.jira.as_ref().is_some_and(|j| j.jql.is_some())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocsSource {
    /// The checkout holding `backlog/`, `design/` and `feature/`.
    pub root: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JiraSource {
    pub site: String,
    /// Where new tickets go.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// The tickets that are this board's items. Without it, tickets only enrich links.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jql: Option<String>,
    /// Put on new tickets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GithubSource {
    /// Where your PRs are looked for.
    pub org: String,
    /// Repos whose open PRs are items when they have no ticket.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repos: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecSource {
    pub name: String,
    /// Run with `sh -c`; prints one JSON `Signal` a line.
    pub command: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NewBoard {
    pub slug: String,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BoardPatch {
    pub base_rev: Option<i64>,
    pub slug: Option<String>,
    pub name: Option<String>,
    pub archived: Option<bool>,
}

// ---- items ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Fixed,
    Recorded,
    Answered,
    HandedOff,
    NoAction,
    WontDo,
}

impl Outcome {
    pub const ALL: [Self; 6] = [
        Self::Fixed,
        Self::Recorded,
        Self::Answered,
        Self::HandedOff,
        Self::NoAction,
        Self::WontDo,
    ];
    pub fn key(self) -> &'static str {
        match self {
            Self::Fixed => "fixed",
            Self::Recorded => "recorded",
            Self::Answered => "answered",
            Self::HandedOff => "handed_off",
            Self::NoAction => "no_action",
            Self::WontDo => "wont_do",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Fixed => "Fixed",
            Self::Recorded => "Recorded on a ticket",
            Self::Answered => "Answered",
            Self::HandedOff => "Handed off",
            Self::NoAction => "No action needed",
            Self::WontDo => "Won't do",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().to_lowercase().replace([' ', '-'], "_");
        Self::ALL.into_iter().find(|o| o.key() == s)
    }
}

/// How an item ended. `to` is who took it, for a hand-off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Closed {
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// Set by the store.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

/// Held on someone, until a date, or both.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<String>,
    /// `YYYY-MM-DD`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

/// The local record of an item: what no source holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: i64,
    pub rev: i64,
    pub board_id: i64,
    pub title: String,
    pub brief: String,
    pub waiting: Option<Waiting>,
    pub closed: Option<Closed>,
    /// Ticket key, doc name and PR this item stands for, when it has them.
    pub ticket: Option<String>,
    pub doc: Option<String>,
    pub pr: Option<String>,
    pub deleted: bool,
    pub created_at: String,
    pub updated_at: String,
    pub updated_by: String,
    pub links: Vec<Link>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NewItem {
    pub title: String,
    pub brief: Option<String>,
    #[serde(default)]
    pub links: Vec<String>,
}

/// Absent leaves a field alone; `Some(None)` clears it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ItemPatch {
    pub base_rev: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brief: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub waiting: Option<Option<Waiting>>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub closed: Option<Option<Closed>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deleted: Option<bool>,
}

fn present<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NewLink {
    pub url: String,
    pub label: Option<String>,
}

// ---- local coordination ----

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Claim {
    pub actor: String,
    pub session: String,
    /// The worktree or directory the session works in.
    pub place: String,
    pub at: String,
    pub beat: String,
    pub stale: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NewAsk {
    pub question: String,
    #[serde(default)]
    pub options: Vec<String>,
    /// What the asker proceeds on until answered.
    #[serde(default)]
    pub default: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    pub id: i64,
    pub item_id: i64,
    pub at: String,
    pub by: String,
    pub question: String,
    pub options: Vec<String>,
    pub default: Option<String>,
    pub answer: Option<String>,
    pub answered_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Occurrence {
    #[serde(default)]
    pub at: Option<String>,
    #[serde(default, rename = "where")]
    pub place: Option<String>,
    #[serde(default)]
    pub text: String,
}

// ---- writes to a source ----

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "to", rename_all = "snake_case")]
pub enum Write {
    Status(Phase),
    Priority(Priority),
    Assignee(Option<Person>),
    Comment(String),
    /// Markdown.
    Description(String),
    Create(NewTicket),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewTicket {
    pub title: String,
    pub issue_type: String,
    pub priority: Option<Priority>,
    pub parent: Option<String>,
    pub description: String,
}

impl Write {
    pub fn field(&self) -> &'static str {
        match self {
            Self::Status(_) => "status",
            Self::Priority(_) => "priority",
            Self::Assignee(_) => "assignee",
            Self::Comment(_) => "comment",
            Self::Description(_) => "description",
            Self::Create(_) => "ticket",
        }
    }
    pub fn text(&self) -> String {
        match self {
            Self::Status(p) => p.name().into(),
            Self::Priority(p) => p.name().into(),
            Self::Assignee(p) => p.as_ref().map_or("Unassigned".into(), |p| p.name.clone()),
            Self::Comment(t) | Self::Description(t) => t.clone(),
            Self::Create(t) => t.title.clone(),
        }
    }
    /// What the write would replace, on a ticket as read. `None` for writes that only add.
    pub fn current(&self, t: &Ticket) -> Option<Write> {
        Some(match self {
            Self::Status(_) => Self::Status(t.phase),
            Self::Priority(_) => Self::Priority(t.priority?),
            Self::Assignee(_) => Self::Assignee(t.assignee.clone()),
            Self::Description(_) => Self::Description(t.description.clone()),
            Self::Comment(_) | Self::Create(_) => return None,
        })
    }
    /// Show the write on a cached ticket before the source confirms it.
    pub fn apply(&self, t: &mut Ticket) {
        match self {
            Self::Status(p) => {
                t.phase = *p;
                t.status = p.name().into();
            }
            Self::Priority(p) => t.priority = Some(*p),
            Self::Assignee(p) => t.assignee = p.clone(),
            Self::Description(d) => t.description = d.clone(),
            Self::Comment(_) | Self::Create(_) => {}
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpState {
    Queued,
    Sending,
    Done,
    Failed,
    Dropped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Op {
    pub id: i64,
    pub item_id: i64,
    /// The ticket it writes to; none for a create.
    pub target: Option<String>,
    /// Attempts begun.
    pub tries: i64,
    pub actor: String,
    pub at: String,
    pub write: Write,
    /// What the field held when the write was asked for.
    pub from: Option<Write>,
    pub state: OpState,
    pub error: Option<String>,
}

// ---- the derived view ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Turn {
    You,
    Agents,
    Others,
    Queue,
    Closed,
}

/// In order of urgency within a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verb {
    Answer,
    Retry,
    Recurred,
    Merge,
    FixCi,
    Rebase,
    Address,
    ReviewPr,
    CloseOut,
    Fold,
    Chase,
    Check,
    Finish,
    Start,
    PickUp,
    Sync,
    Working,
    Review,
    Stacked,
    Wait,
    Theirs,
    Queued,
    Held,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Next {
    pub turn: Turn,
    pub verb: Verb,
    /// What the move is on: a PR, a doc, a person, a field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
}

/// A ticket field that disagrees with the doc and PRs it projects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Drift {
    pub field: String,
    pub have: String,
    pub want: String,
    /// The write that settles it, when brd can.
    pub fix: Option<Write>,
}

/// A PR as an item shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RowPr {
    #[serde(flatten)]
    pub pr: Pr,
    /// The open PR it is stacked on.
    pub stacked_on: Option<u64>,
    pub next: Option<Verb>,
}

/// One line of the list, with everything the item panel needs except long text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub id: i64,
    pub rev: i64,
    /// Ticket key, when there is one.
    pub key: Option<String>,
    pub url: Option<String>,
    pub title: String,
    /// `epic`, `story`, `task`, `bug`, `idea` (doc only), `pr`, `local`.
    pub kind: String,
    pub stage: Option<Stage>,
    pub phase: Option<Phase>,
    pub priority: Option<Priority>,
    pub assignee: Option<Person>,
    pub mine: bool,
    pub parent: Option<Parent>,
    pub next: Vec<Next>,
    pub prs: Vec<RowPr>,
    pub drift: Vec<Drift>,
    pub claim: Option<Claim>,
    pub asks: Vec<Ask>,
    /// Pending and failed writes.
    pub ops: Vec<Op>,
    pub sentry: Vec<Sentry>,
    pub signals: Vec<Signal>,
    pub links: Vec<Link>,
    pub brief: String,
    pub seen: Vec<Occurrence>,
    pub waiting: Option<Waiting>,
    pub closed: Option<Closed>,
    /// Something changed since you last looked that you didn't do.
    pub unread: bool,
    /// Acknowledged and unchanged since: out of the way until it changes.
    pub quiet: bool,
    pub updated_at: String,
}

impl Row {
    pub fn turn(&self) -> Turn {
        self.next.first().map_or(Turn::Queue, |n| n.turn)
    }
    /// The short name people use for it: its key, else its PR, else its id.
    pub fn name(&self) -> String {
        match (&self.key, self.kind.as_str(), self.prs.first()) {
            (Some(k), ..) => k.clone(),
            (None, "pr", Some(p)) => p.pr.id().short(),
            _ => format!("#{}", self.id),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceState {
    pub source: String,
    /// Last successful fetch.
    pub at: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardView {
    pub board: Board,
    pub rows: Vec<Row>,
    pub sync: Vec<SourceState>,
    /// People seen on the board's tickets, you first: who an assignee can be.
    pub people: Vec<Person>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardSummary {
    #[serde(flatten)]
    pub board: Board,
    /// Of `you`, those that hold someone or something up.
    pub pressing: u32,
    pub you: u32,
    pub agents: u32,
    pub others: u32,
    pub queue: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Detail {
    pub row: Row,
    pub doc: Option<Doc>,
    pub description: String,
    pub comments: Vec<Comment>,
    pub projection: Option<Projection>,
    pub activity: Vec<Activity>,
}

/// The description a doc wants its ticket to have, beside the one it has.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Projection {
    pub have: String,
    pub want: String,
    /// The ticket's text isn't what brd last pushed, so replacing it loses someone's words.
    pub edited: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub field: String,
    pub from: Value,
    pub to: Value,
}

/// Something that happened to an item, here or at a source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Activity {
    pub at: String,
    /// Who, for a local change; the source for a remote one.
    pub by: String,
    /// What it happened to: `item`, `link`, a PR, a ticket.
    pub on: String,
    pub changes: Vec<Change>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PushRequest {
    #[serde(default)]
    pub description: bool,
    #[serde(default)]
    pub force: bool,
}

impl Turn {
    pub fn words(self) -> &'static str {
        match self {
            Self::You => "you",
            Self::Agents => "agents",
            Self::Others => "others",
            Self::Queue => "queue",
            Self::Closed => "closed",
        }
    }
}

impl Verb {
    /// Tidying up: nobody waits for it.
    pub fn housekeeping(self) -> bool {
        matches!(self, Self::Check | Self::Fold | Self::Sync)
    }
    pub fn words(self) -> &'static str {
        match self {
            Self::Answer => "answer",
            Self::Retry => "retry",
            Self::Recurred => "recurred",
            Self::Merge => "merge",
            Self::FixCi => "fix CI",
            Self::Rebase => "rebase",
            Self::Address => "address review",
            Self::ReviewPr => "review",
            Self::CloseOut => "close out",
            Self::Fold => "fold doc",
            Self::Chase => "chase",
            Self::Check => "check",
            Self::Finish => "finish draft",
            Self::Start => "start",
            Self::PickUp => "pick up",
            Self::Sync => "sync",
            Self::Working => "working",
            Self::Review => "in review",
            Self::Stacked => "stacked",
            Self::Wait => "waiting on",
            Self::Theirs => "with",
            Self::Queued => "queued",
            Self::Held => "held",
            Self::Closed => "closed",
        }
    }
}

/// What the filter line and `brd ls` accept: words, and `turn:`, `is:`, `who:`, `repo:` terms. All
/// must match.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Filter(Vec<String>);

impl Filter {
    pub fn parse(s: &str) -> Self {
        Self(s.split_whitespace().map(str::to_lowercase).collect())
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn matches(&self, r: &Row) -> bool {
        let has = |hay: &str, needle: &str| hay.to_lowercase().contains(needle);
        self.0.iter().all(|t| match t.split_once(':') {
            Some(("turn", v)) => r.turn().words().starts_with(v),
            Some(("who", v)) => {
                r.assignee.as_ref().is_some_and(|p| has(&p.name, v))
                    || r.claim.as_ref().is_some_and(|c| has(&c.actor, v))
            }
            Some(("repo", v)) => r
                .prs
                .iter()
                .any(|p| p.pr.state.live() && has(&p.pr.repo, v)),
            Some(("is", v)) => {
                r.kind.starts_with(v)
                    || (v == "unread" && r.unread)
                    || r.next
                        .iter()
                        .any(|n| n.verb.words().replace(' ', "-").starts_with(v))
            }
            _ => {
                has(&r.title, t)
                    || has(&r.name(), t)
                    || r.id.to_string() == t.trim_start_matches('#')
                    || r.parent
                        .as_ref()
                        .is_some_and(|p| has(&p.title, t) || has(&p.key, t))
                    || r.prs.iter().any(|p| has(&p.pr.id().short(), t))
                    || r.links.iter().any(|l| has(&l.short_text(), t))
            }
        })
    }
}
