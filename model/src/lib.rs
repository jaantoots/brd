//! Shapes shared by the store, server, CLI and web UI, and the rules that say where an item
//! stands (see DESIGN.md).

pub mod derive;
pub mod judging;
mod link;
mod remote;
pub mod review;
pub mod rules;
pub mod words;

pub use judging::{Judge, Judged, Judging, Reviewer, Standing, Tokens};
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
    /// The checkout with the docs and `tracks.toml`, which says how to read them.
    pub root: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JiraSource {
    pub site: String,
    /// Where new tickets go. A board with docs can leave this and the next two to `tracks.toml`.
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
    /// What a local board's item goes by. Others go by their ticket, doc or PR.
    pub number: Option<i64>,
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
    /// Out of sight until it closes.
    pub hidden: bool,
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
    pub hidden: Option<bool>,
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
    Title(String),
    Comment(String),
    /// Markdown.
    Description(String),
    Create(NewTicket),
    /// On a PR, which is the op's target.
    Label(Labelling),
    /// Whether a PR, which is the op's target, is a draft.
    Draft(bool),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Labelling {
    pub name: String,
    pub on: bool,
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
            Self::Title(_) => "title",
            Self::Comment(_) => "comment",
            Self::Description(_) => "description",
            Self::Create(_) => "ticket",
            Self::Label(_) => "label",
            Self::Draft(_) => "draft",
        }
    }
    pub fn text(&self) -> String {
        match self {
            Self::Status(p) => p.name().into(),
            Self::Priority(p) => p.name().into(),
            Self::Assignee(p) => p.as_ref().map_or("Unassigned".into(), |p| p.name.clone()),
            Self::Title(t) | Self::Comment(t) | Self::Description(t) => t.clone(),
            Self::Create(t) => t.title.clone(),
            Self::Label(l) if l.on => l.name.clone(),
            Self::Label(l) => format!("no {}", l.name),
            Self::Draft(true) => "draft".into(),
            Self::Draft(false) => "out of draft".into(),
        }
    }
    /// What takes back a write to a PR, which is there or not. `None` for writes to a ticket.
    pub fn reverse(&self) -> Option<Write> {
        match self {
            Self::Label(l) => Some(Self::Label(Labelling {
                name: l.name.clone(),
                on: !l.on,
            })),
            Self::Draft(on) => Some(Self::Draft(!on)),
            _ => None,
        }
    }
    /// Whether an open PR shows it.
    pub fn shown_by(&self, p: &Pr) -> bool {
        match self {
            Self::Label(l) => p.label(&l.name).is_some() == l.on,
            Self::Draft(true) => p.state == PrState::Draft,
            Self::Draft(false) => p.state == PrState::Open,
            _ => false,
        }
    }
    /// What the write would replace, on a ticket as read. `None` for writes that only add.
    pub fn current(&self, t: &Ticket) -> Option<Write> {
        Some(match self {
            Self::Status(_) => Self::Status(t.phase),
            Self::Priority(_) => Self::Priority(t.priority?),
            Self::Assignee(_) => Self::Assignee(t.assignee.clone()),
            Self::Title(_) => Self::Title(t.title.clone()),
            Self::Description(_) => Self::Description(t.description.clone()),
            Self::Comment(_) | Self::Create(_) | Self::Label(_) | Self::Draft(_) => return None,
        })
    }
    /// Show the write on a cached PR.
    pub fn apply_to_pr(&self, p: &mut Pr, op: &Op) {
        match self {
            Self::Label(l) => {
                p.labels.retain(|x| x.name != l.name);
                if l.on {
                    p.labels.push(Label {
                        name: l.name.clone(),
                        at: Some(op.at.clone()),
                        by: None,
                    });
                }
            }
            Self::Draft(true) if p.state.live() => p.state = PrState::Draft,
            Self::Draft(false) if p.state.live() => p.state = PrState::Open,
            _ => {}
        }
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
            Self::Title(s) => t.title = s.clone(),
            Self::Description(d) => t.description = d.clone(),
            Self::Comment(_) | Self::Create(_) | Self::Label(_) | Self::Draft(_) => {}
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

/// Where an item stands, in its source's own terms. The list groups by it, in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Every PR that needs an approval is ready for it or has it.
    Approval,
    /// Started: in progress or in review at Jira, which moves tickets between the two by itself.
    Progress,
    /// No ticket says more: a local item, a loose PR, a doc that should have a ticket.
    Open,
    Todo,
    /// A doc that needs no ticket yet and has none.
    Idea,
    /// Put out of sight by you, until it closes.
    Hidden,
    Closed,
}

/// Something true of an item now. What to do about it is not brd's to say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Is {
    /// An agent's question is open.
    Question,
    /// What you said or did is for an agent, and none has it yet.
    Untold,
    /// Jira or GitHub refused a write.
    Refused,
    /// A linked Sentry issue has fired since the item was closed.
    Recurred,
    /// The date it waited until has come.
    Due,
    Waiting,
    /// The ticket disagrees with its doc or PRs.
    Differs,
    /// Every PR is merged and the item is open.
    Merged,
    CiFailing,
    Conflict,
    Changes,
    Threads,
    /// Committed to since it was marked ready for approval, and you haven't reviewed all of it.
    Moved,
    /// Pushed to since you last had its code open, with lines you haven't reviewed.
    Pushed,
    Approved,
    /// Its author has settled the intent, and it waits for an approval.
    Ready,
    /// Your review is asked for.
    ReviewAsked,
    /// Out of draft, with nothing said about its approval.
    Out,
    Draft,
    Stacked,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    pub is: Is,
    /// What it is about: a PR, a doc, a person, a field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub count: u32,
}

/// A ticket field that disagrees with the doc and PRs it projects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Drift {
    pub field: String,
    pub have: String,
    pub want: String,
    /// The write that settles it, when brd can.
    pub fix: Option<Write>,
    /// What it goes against, in the words of `tracks.toml`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
}

/// A PR as an item shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RowPr {
    #[serde(flatten)]
    pub pr: Pr,
    /// The open PR it is stacked on.
    pub stacked_on: Option<u64>,
    /// What is true of it.
    pub is: Vec<Is>,
    /// How far you are with its code, once you have begun.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<review::Progress>,
    /// What says it is ready for approval in its repo, where that is yours to say or take back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<Write>,
    /// You wrote it, so whether it is a draft is yours to say.
    #[serde(default)]
    pub mine: bool,
}

/// One line of the list, with everything the item panel needs except long text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub id: i64,
    /// Of a local board's item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<i64>,
    pub rev: i64,
    /// Ticket key, when there is one.
    pub key: Option<String>,
    pub url: Option<String>,
    pub title: String,
    /// `epic`, `story`, `task`, `bug`, `idea` (doc only), `pr`, `local`.
    pub kind: String,
    pub status: Status,
    /// The directory of its doc.
    pub stage: Option<String>,
    /// The name of its doc.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc: Option<String>,
    pub phase: Option<Phase>,
    pub priority: Option<Priority>,
    pub assignee: Option<Person>,
    pub mine: bool,
    pub parent: Option<Parent>,
    pub facts: Vec<Fact>,
    pub prs: Vec<RowPr>,
    pub drift: Vec<Drift>,
    pub claim: Option<Claim>,
    /// While a PR is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub judged: Option<Standing>,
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
    pub updated_at: String,
}

impl Row {
    pub fn is(&self, is: Is) -> bool {
        self.facts.iter().any(|f| f.is == is)
    }
    /// It only gathers tickets: the work, and so the list by status, is those.
    pub fn epic(&self) -> bool {
        self.kind == "epic"
    }
    /// Closed, and nothing to tell: only a search or `--all` brings it up.
    pub fn over(&self) -> bool {
        self.status == Status::Closed && self.facts.is_empty()
    }
    /// The short name people use for it: its key, else its doc or PR, else its number here.
    pub fn name(&self) -> String {
        match (&self.key, self.kind.as_str(), self.prs.first()) {
            (Some(k), ..) => k.clone(),
            (None, "idea", _) if self.doc.is_some() => self.doc.clone().unwrap_or_default(),
            (None, "pr", Some(p)) => p.pr.id().short(),
            _ => self
                .number
                .map_or_else(|| self.title.clone(), |n| format!("#{n}")),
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
    /// Not closed or hidden, ideas apart.
    pub open: u32,
    pub ideas: u32,
    /// With an agent's question open.
    pub questions: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Detail {
    pub row: Row,
    pub doc: Option<Doc>,
    pub description: String,
    pub comments: Vec<Comment>,
    pub projection: Option<Projection>,
    pub activity: Vec<Activity>,
    /// The last first.
    pub judgings: Vec<Judging>,
}

/// The description a doc wants its ticket to have, beside the one it has.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Projection {
    pub have: String,
    pub want: String,
    /// The ticket's text isn't what brd last pushed, so replacing it loses someone's words.
    pub edited: bool,
    /// The doc differs from what the git host has, where the links go.
    pub unpushed: bool,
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

/// Say of PRs of an item that they are ready for approval, or drafts, or no longer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarkRequest {
    /// By `PrId::key`; none for all that can be.
    #[serde(default)]
    pub prs: Vec<String>,
    pub on: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PushRequest {
    #[serde(default)]
    pub description: bool,
    #[serde(default)]
    pub force: bool,
}

/// A coding agent that can be started; for Claude, also the account it is signed in as.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agent {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}

impl Agent {
    pub fn words(&self) -> String {
        match &self.account {
            Some(a) => format!("{} {a}", self.kind),
            None => self.kind.clone(),
        }
    }
}

/// Where a new agent on an item would start, and which it can be.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Launch {
    pub agents: Vec<Agent>,
    /// The label of the herdr workspace.
    pub workspace: String,
    /// There is none yet.
    pub new: bool,
}

/// What to start an agent on an item with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Prompt {
    pub agent: Agent,
    /// Where it was said to start; elsewhere it doesn't.
    pub workspace: String,
    pub text: String,
}

impl Status {
    pub const ALL: [Self; 7] = [
        Self::Approval,
        Self::Progress,
        Self::Open,
        Self::Todo,
        Self::Idea,
        Self::Hidden,
        Self::Closed,
    ];
    pub fn words(self) -> &'static str {
        match self {
            Self::Approval => "ready for approval",
            Self::Progress => "in progress",
            Self::Open => "open",
            Self::Todo => "to do",
            Self::Idea => "idea",
            Self::Hidden => "hidden",
            Self::Closed => "closed",
        }
    }
}

impl Is {
    /// Said by the PRs' own marks already.
    pub fn of_pr(self) -> bool {
        self >= Self::Merged
    }
    pub fn words(self) -> &'static str {
        match self {
            Self::Question => "question",
            Self::Untold => "no agent told",
            Self::Refused => "write refused",
            Self::Recurred => "fired again",
            Self::Due => "waited until",
            Self::Waiting => "waiting",
            Self::Differs => "differs",
            Self::Merged => "all PRs merged",
            Self::CiFailing => "CI failing",
            Self::Conflict => "conflict",
            Self::Changes => "changes requested",
            Self::Threads => "threads open",
            Self::Moved => "commits since marked ready",
            Self::Pushed => "new code to review",
            Self::Approved => "approved",
            Self::Ready => "ready for approval",
            Self::ReviewAsked => "your review asked",
            Self::Out => "out of draft",
            Self::Draft => "draft",
            Self::Stacked => "stacked",
        }
    }
}

/// What the filter line and `brd ls` accept: words, and `status:`, `stage:`, `is:`, `who:`, `repo:` terms. All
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
            Some(("status", v)) => {
                let phase = r.phase.map_or("", Phase::name).to_lowercase();
                [r.status.words(), &phase]
                    .iter()
                    .any(|s| s.replace(' ', "-").contains(v))
            }
            Some(("stage", v)) => r.stage.as_ref().is_some_and(|s| has(s, v)),
            Some(("who", "me")) => r.mine,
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
                    || (v == "claimed" && r.claim.as_ref().is_some_and(|c| !c.stale))
                    || (r.facts.iter())
                        .any(|f| f.is.words().to_lowercase().replace(' ', "-").starts_with(v))
            }
            _ => {
                has(&r.title, t)
                    || has(&r.name(), t)
                    || (r.number).is_some_and(|n| n.to_string() == t.trim_start_matches('#'))
                    || r.parent
                        .as_ref()
                        .is_some_and(|p| has(&p.title, t) || has(&p.key, t))
                    || r.prs.iter().any(|p| has(&p.pr.id().short(), t))
                    || r.links.iter().any(|l| has(&l.short_text(), t))
            }
        })
    }
}
