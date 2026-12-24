//! A PR's diff as the review page shows it. What you have reviewed is kept by line, not by
//! position: see `src/review/diff.rs` for what makes two lines the same.

use serde::{Deserialize, Serialize};

use crate::{Pr, PrId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    #[serde(rename = " ")]
    Context,
    #[serde(rename = "-")]
    Old,
    #[serde(rename = "+")]
    New,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiffLine {
    #[serde(rename = "k")]
    pub kind: Kind,
    /// Its number on the old side, unless it is new.
    #[serde(rename = "o", default, skip_serializing_if = "Option::is_none")]
    pub old: Option<u32>,
    /// Its number on the new side, unless it is gone.
    #[serde(rename = "n", default, skip_serializing_if = "Option::is_none")]
    pub new: Option<u32>,
    #[serde(rename = "t")]
    pub text: String,
    /// The file ends here without a newline.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub noeol: bool,
    /// What a changed line is marked by; empty on context.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Hunk {
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    /// What git says encloses it.
    pub section: String,
    pub lines: Vec<DiffLine>,
}

impl Hunk {
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        (self.lines.iter())
            .map(|l| l.id.as_str())
            .filter(|i| !i.is_empty())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileStatus {
    Added,
    Deleted,
    #[default]
    Modified,
    Renamed,
    Copied,
}

impl FileStatus {
    pub fn name(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Deleted => "deleted",
            Self::Modified => "modified",
            Self::Renamed => "renamed",
            Self::Copied => "copied",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FileDiff {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    pub status: FileStatus,
    /// Blobs, for their full text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_mode: Option<String>,
    pub binary: bool,
    pub hunks: Vec<Hunk>,
    /// What a change without lines is marked by: a rename, a mode, a binary or an empty file.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub meta_id: String,
    pub additions: u32,
    pub deletions: u32,
    /// Written by a tool, so folded.
    pub generated: bool,
}

impl FileDiff {
    /// Everything there is to review in it.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        (Some(self.meta_id.as_str()).filter(|i| !i.is_empty()))
            .into_iter()
            .chain(self.hunks.iter().flat_map(Hunk::ids))
    }

    /// A submodule's commit: there is no text to read.
    pub fn is_gitlink(&self) -> bool {
        [&self.old_mode, &self.new_mode]
            .into_iter()
            .flatten()
            .any(|m| m == "160000")
    }
}

/// How far you are with a PR.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    /// Changed lines, and those you have not reviewed.
    pub total: u32,
    pub left: u32,
    /// It was pushed to since you last had it open.
    pub moved: bool,
}

impl Progress {
    pub fn done(&self) -> bool {
        self.left == 0
    }
}

/// What the review page opens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Opened {
    pub pr: Pr,
    pub merge_base: String,
    pub files: Vec<FileDiff>,
    /// Ids you have marked, in any version of the PR.
    pub reviewed: Vec<String>,
    /// The head when you had it open before, if it has moved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
}

/// Lines marked as reviewed, or no longer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Marking {
    pub ids: Vec<String>,
    pub on: bool,
}

/// How a piece of code is coloured. The order is that of `Token::ALL`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    Plain,
    Comment,
    String,
    Number,
    Keyword,
    Type,
    Function,
    Variable,
    Tag,
    Attribute,
}

impl Token {
    pub const ALL: [Self; 10] = [
        Self::Plain,
        Self::Comment,
        Self::String,
        Self::Number,
        Self::Keyword,
        Self::Type,
        Self::Function,
        Self::Variable,
        Self::Tag,
        Self::Attribute,
    ];

    /// Its class in the stylesheet.
    pub fn class(self) -> &'static str {
        match self {
            Self::Plain => "",
            Self::Comment => "t-com",
            Self::String => "t-str",
            Self::Number => "t-num",
            Self::Keyword => "t-key",
            Self::Type => "t-typ",
            Self::Function => "t-fun",
            Self::Variable => "t-var",
            Self::Tag => "t-tag",
            Self::Attribute => "t-att",
        }
    }

    pub fn of(n: u8) -> Self {
        Self::ALL.get(n as usize).copied().unwrap_or(Self::Plain)
    }
}

/// A file's text by line, each cut where the colour changes: the token's place in `Token::ALL`,
/// and the text.
pub type Text = Vec<Vec<(u8, String)>>;

impl PrId {
    /// `owner/repo/n`, as in a path.
    pub fn path(&self) -> String {
        format!("{}/{}/{}", self.owner, self.repo, self.number)
    }
}
