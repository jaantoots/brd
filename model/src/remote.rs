//! What brd knows about the outside: one normalised shape per kind of source. Derivation reads
//! only these, never a source's own format.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Remote {
    Doc(Doc),
    Ticket(Ticket),
    Pr(Pr),
    Sentry(Sentry),
    Signal(Signal),
}

impl Remote {
    /// Identity across fetches. A doc keeps its name as it moves between stage directories.
    pub fn key(&self) -> String {
        match self {
            Self::Doc(d) => doc_key(&d.root, &d.name),
            Self::Ticket(t) => ticket_key(&t.key),
            Self::Pr(p) => p.id().key(),
            Self::Sentry(s) => sentry_key(&s.id),
            Self::Signal(s) => format!("signal:{}/{}/{}", s.source, s.item, s.name),
        }
    }

    /// The fields whose change is worth telling someone about, as `(name, value)`.
    pub fn telling(&self) -> Vec<(&'static str, String)> {
        let s = |v: &dyn std::fmt::Debug| format!("{v:?}").to_lowercase();
        match self {
            Self::Doc(d) => vec![("stage", d.stage.clone()), ("doc", d.status.clone())],
            Self::Ticket(t) => vec![
                ("status", t.status.clone()),
                ("priority", s(&t.priority)),
                (
                    "assignee",
                    t.assignee
                        .as_ref()
                        .map(|p| p.name.clone())
                        .unwrap_or_default(),
                ),
                (
                    "comment",
                    t.comments.last().map(|c| c.id.clone()).unwrap_or_default(),
                ),
            ],
            Self::Pr(p) => vec![
                ("state", s(&p.state)),
                ("review", s(&p.review)),
                ("threads", p.threads.to_string()),
                ("conflict", p.conflict.to_string()),
                // A run in progress is not news, and neither is it passing again.
                ("ci", if p.ci == Ci::Fail { "fail" } else { "" }.into()),
            ],
            Self::Sentry(i) => vec![("last_seen", i.last_seen.clone())],
            Self::Signal(i) => vec![("state", s(&i.state))],
        }
    }
}

pub fn doc_key(root: &str, name: &str) -> String {
    format!("doc:{root}/{name}")
}
pub fn ticket_key(key: &str) -> String {
    format!("ticket:{key}")
}
pub fn sentry_key(id: &str) -> String {
    format!("sentry:{id}")
}

/// Most urgent first, so the order sorts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Highest,
    High,
    Medium,
    Low,
    Lowest,
}

impl Priority {
    pub const ALL: [Self; 5] = [
        Self::Highest,
        Self::High,
        Self::Medium,
        Self::Low,
        Self::Lowest,
    ];
    /// Jira's own spelling.
    pub fn name(self) -> &'static str {
        match self {
            Self::Highest => "Highest",
            Self::High => "High",
            Self::Medium => "Medium",
            Self::Low => "Low",
            Self::Lowest => "Lowest",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|p| p.name().eq_ignore_ascii_case(s.trim()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PrId {
    pub owner: String,
    pub repo: String,
    pub number: u64,
}

impl PrId {
    /// Its address, `owner/repo#n`, or `repo#n` in `org`.
    pub fn parse(text: &str, org: Option<&str>) -> Option<Self> {
        let text = text.trim();
        let (repo, number) = match text.strip_prefix("https://github.com/") {
            Some(path) => {
                let (repo, rest) = path.split_once("/pull/")?;
                (repo, rest.split(['/', '?', '#']).next()?)
            }
            None => text.split_once('#')?,
        };
        let (owner, repo) = match repo.split_once('/') {
            Some(at) => at,
            None => (org?, repo),
        };
        let plain = |s: &str| {
            let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
            !s.is_empty() && s.chars().all(ok)
        };
        (plain(owner) && plain(repo)).then_some(())?;
        Some(Self {
            owner: owner.into(),
            repo: repo.into(),
            number: number.parse().ok()?,
        })
    }
    pub fn key(&self) -> String {
        format!("pr:{}/{}#{}", self.owner, self.repo, self.number).to_lowercase()
    }
    pub fn short(&self) -> String {
        format!("{}#{}", self.repo, self.number)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Doc {
    /// The repo checkout the doc was read from.
    pub root: String,
    /// Path inside it, e.g. `feature/drafts.md`.
    pub path: String,
    /// File stem: what identifies the work item as it moves between stages.
    pub name: String,
    /// The directory it is in.
    pub stage: String,
    pub title: String,
    pub ticket: Option<String>,
    pub priority: Option<Priority>,
    /// Markdown between the title and the first section, without the status block.
    pub lede: String,
    pub status: String,
    pub next: String,
    /// All of its text but the title and the status block.
    #[serde(default)]
    pub body: String,
    pub prs: Vec<PrId>,
    /// On the git host, when the checkout has one.
    pub url: Option<String>,
    /// The same at a commit, so that it outlives the doc. None while the host lacks what the
    /// checkout has.
    #[serde(default)]
    pub permalink: Option<String>,
}

impl Doc {
    /// It differs from what the git host has, so a link pinned to a commit wouldn't show it.
    pub fn unpushed(&self) -> bool {
        self.url.is_some() && self.permalink.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Todo,
    Progress,
    Review,
    Done,
    Wont,
}

impl Phase {
    pub fn closed(self) -> bool {
        matches!(self, Self::Done | Self::Wont)
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Todo => "To do",
            Self::Progress => "In progress",
            Self::Review => "In review",
            Self::Done => "Done",
            Self::Wont => "Won't do",
        }
    }
    /// From a workflow status name and Jira's category for it.
    pub fn of(status: &str, category: &str) -> Self {
        let s = status.to_lowercase();
        match category {
            "done" if s.contains("won't") || s.contains("wont") || s.contains("cancel") => {
                Self::Wont
            }
            "done" => Self::Done,
            "new" => Self::Todo,
            _ if s.contains("review") => Self::Review,
            _ => Self::Progress,
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        let s: String = s
            .to_lowercase()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        Some(match s.as_str() {
            "todo" | "open" => Self::Todo,
            "progress" | "inprogress" | "doing" => Self::Progress,
            "review" | "inreview" => Self::Review,
            "done" => Self::Done,
            "wont" | "wontdo" => Self::Wont,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Parent {
    pub key: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    pub id: String,
    pub author: String,
    pub at: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ticket {
    pub key: String,
    pub url: String,
    pub title: String,
    pub phase: Phase,
    /// The workflow's own name for the status.
    pub status: String,
    /// `epic`, `story`, `task`, `bug`, …
    pub issue_type: String,
    pub priority: Option<Priority>,
    pub assignee: Option<Person>,
    pub parent: Option<Parent>,
    pub labels: Vec<String>,
    /// As markdown.
    pub description: String,
    pub comments: Vec<Comment>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrState {
    Open,
    Draft,
    Merged,
    Closed,
}

impl PrState {
    pub fn live(self) -> bool {
        matches!(self, Self::Open | Self::Draft)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ci {
    None,
    Pending,
    Pass,
    Fail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Review {
    /// The base branch asks for no review.
    None,
    Required,
    Changes,
    Approved,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pr {
    pub owner: String,
    pub repo: String,
    pub number: u64,
    pub url: String,
    pub title: String,
    pub author: String,
    pub state: PrState,
    pub ci: Ci,
    pub review: Review,
    /// Unresolved review threads.
    pub threads: u32,
    pub conflict: bool,
    pub base: String,
    pub head: String,
    /// The commit it is at.
    #[serde(default)]
    pub head_sha: String,
    /// The base is the repo's default branch.
    pub on_default: bool,
    pub reviewers: Vec<String>,
    /// Logins asked for a review that haven't given one.
    pub requested: Vec<String>,
    pub additions: u32,
    pub deletions: u32,
    #[serde(default)]
    pub labels: Vec<Label>,
    /// When its last commit was written; rebasing it doesn't change that.
    #[serde(default)]
    pub written_at: String,
    pub updated_at: String,
}

/// On a PR, with who put it there last and when.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Label {
    pub name: String,
    pub at: Option<String>,
    pub by: Option<String>,
}

impl Pr {
    pub fn id(&self) -> PrId {
        PrId {
            owner: self.owner.clone(),
            repo: self.repo.clone(),
            number: self.number,
        }
    }
    /// The ticket key its title starts with.
    pub fn ticket(&self) -> Option<&str> {
        let (key, rest) = self.title.split_at(ticket_prefix(&self.title)?);
        rest.starts_with([':', ' ', ']']).then_some(key)
    }
    pub fn label(&self, name: &str) -> Option<&Label> {
        self.labels.iter().find(|l| l.name == name)
    }
    /// The title without its ticket key.
    pub fn bare_title(&self) -> &str {
        match self.ticket() {
            Some(k) => self.title[k.len()..].trim_start_matches([':', ' ', ']']),
            None => &self.title,
        }
    }
}

/// Length of a leading ticket key (`PA-123`).
fn ticket_prefix(s: &str) -> Option<usize> {
    let dash = s.find('-')?;
    let (project, rest) = (&s[..dash], &s[dash + 1..]);
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    (project.len() > 1
        && digits > 0
        && project.starts_with(|c: char| c.is_ascii_uppercase())
        && project
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()))
    .then_some(dash + 1 + digits)
}

pub fn is_ticket_key(s: &str) -> bool {
    ticket_prefix(s) == Some(s.len())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sentry {
    pub id: String,
    pub url: String,
    pub title: String,
    pub status: String,
    pub count: u64,
    pub first_seen: String,
    pub last_seen: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalState {
    Ok,
    Busy,
    Bad,
}

/// A small labelled state an exec source attaches to an item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Signal {
    #[serde(default)]
    pub source: String,
    /// An item reference: a ticket key, a doc name, `repo#n`, an item id, or a PR's branch.
    pub item: String,
    pub name: String,
    pub state: SignalState,
    #[serde(default)]
    pub url: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pr_goes_by_its_address_or_name() {
        let is = |t: &str, org: Option<&str>| PrId::parse(t, org).map(|p| p.key());
        let it = Some("pr:acme/api#7".to_string());
        let url = "https://github.com/acme/api/pull/7";
        assert_eq!(is(url, None), it);
        assert_eq!(is(&format!("{url}/files#diff-1"), None), it);
        assert_eq!(is(" acme/api#7 ", None), it);
        assert_eq!(is("api#7", Some("acme")), it);
        for no in [
            "api#7",
            "https://github.com/acme/api",
            "a b/api#7",
            "#7",
            "acme/api#x",
        ] {
            assert_eq!(is(no, None), None, "{no}");
        }
    }

    #[test]
    fn ticket_keys() {
        assert!(is_ticket_key("PA-1068"));
        for bad in ["PA-", "pa-1", "PA2068", "P-1", "PA-1x", "-1", ""] {
            assert!(!is_ticket_key(bad), "{bad}");
        }
        assert_eq!(ticket_prefix("PA-12: title"), Some(5));
        assert_eq!(ticket_prefix("Re-do 12"), None);
    }

    #[test]
    fn phases_follow_the_category_then_the_name() {
        assert_eq!(Phase::of("In Review", "indeterminate"), Phase::Review);
        assert_eq!(Phase::of("In Progress", "indeterminate"), Phase::Progress);
        assert_eq!(Phase::of("WON'T DO", "done"), Phase::Wont);
        assert_eq!(Phase::of("Released", "done"), Phase::Done);
        assert_eq!(Phase::parse("in review"), Some(Phase::Review));
        assert_eq!(Phase::parse("won't do"), Some(Phase::Wont));
    }
}
