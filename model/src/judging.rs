//! What an independent reviewer made of an item: whether you should put your name to it.

use serde::{Deserialize, Serialize};

use crate::{PrId, PrState, Row};

/// Who judges.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reviewer {
    #[default]
    Codex,
    Claude,
}

impl Reviewer {
    pub const ALL: [Self; 2] = [Self::Codex, Self::Claude];

    pub fn name(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
        }
    }

    pub fn model(self) -> &'static str {
        match self {
            Self::Codex => "gpt-6.3-astra",
            Self::Claude => "claude-opus-5-6",
        }
    }
}

impl std::str::FromStr for Reviewer {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let known = Self::ALL.into_iter().find(|r| r.name() == s);
        known.ok_or_else(|| format!("one of {}", Self::ALL.map(Self::name).join(", ")))
    }
}

/// What to judge an item with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Judge {
    #[serde(default)]
    pub with: Reviewer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Judged {
    Running,
    Ready,
    NotReady,
    /// It gave no verdict.
    Failed,
}

impl Judged {
    pub fn words(self) -> &'static str {
        match self {
            Self::Running => "judging",
            Self::Ready => "ready",
            Self::NotReady => "not ready",
            Self::Failed => "no verdict",
        }
    }
}

/// Where an item stands with the reviewer: what the last run that says something says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Standing {
    pub state: Judged,
    /// The PRs aren't what was judged any more.
    pub moved: bool,
}

/// As the model's API counts them: `input` includes `cached`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tokens {
    pub input: u64,
    pub cached: u64,
    pub output: u64,
}

/// One run of the reviewer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Judging {
    pub id: i64,
    pub item_id: i64,
    pub at: String,
    pub by: String,
    pub model: String,
    pub state: Judged,
    /// The PRs it read, each with its head.
    pub prs: Vec<(PrId, String)>,
    /// What it found, or why it gave no verdict.
    pub text: String,
    /// How many commands it ran and images it looked at.
    pub steps: u32,
    /// What it last said it was doing.
    pub doing: String,
    pub ended: Option<String>,
    pub tokens: Option<Tokens>,
    /// In dollars, at the API's prices when it ran.
    pub cost: Option<f64>,
}

impl Judging {
    /// The item's PRs aren't those it read, or not at the same commits. One merged since still is.
    pub fn moved(&self, r: &Row) -> bool {
        let live = r.prs.iter().filter(|p| p.pr.state.live());
        let new = live
            .map(|p| (p.pr.id(), &p.pr.head_sha))
            .any(|(id, head)| !self.prs.iter().any(|(i, h)| *i == id && h == head));
        let still =
            |id: &PrId| (r.prs.iter()).any(|p| p.pr.id() == *id && p.pr.state != PrState::Closed);
        new || self.prs.iter().any(|(id, _)| !still(id))
    }

    /// `23 steps · 1.9M tokens · $2.10`, as far as it is known.
    pub fn spent(&self) -> String {
        let steps = match self.steps {
            0 => None,
            1 => Some("1 step".into()),
            n => Some(format!("{n} steps")),
        };
        let tokens = (self.tokens).map(|t| format!("{} tokens", short(t.input + t.output)));
        let cost = self.cost.map(|c| format!("${c:.2}"));
        let all: Vec<String> = [steps, tokens, cost].into_iter().flatten().collect();
        all.join(" · ")
    }
}

/// `1.9M`, `628k`.
pub fn short(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..999_500 => format!("{:.0}k", n as f64 / 1e3),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

/// `2m 05s`.
pub fn lasted(secs: i64) -> String {
    match secs.max(0) {
        s @ 0..60 => format!("{s}s"),
        s => format!("{}m {:02}s", s / 60, s % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short() {
        let all: Vec<String> = [950, 999_499, 999_500, 4_757_063].map(short).into();
        assert_eq!(all, ["950", "999k", "1.0M", "4.8M"]);
        assert_eq!((lasted(9), lasted(125)), ("9s".into(), "2m 05s".into()));
    }
}
