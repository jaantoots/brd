//! API shapes (see DESIGN.md "HTTP API"). Shared by the store, server and CLI.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Column {
    pub key: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wip_limit: Option<u32>,
    /// Left out of the board view and `brd ls` by default (lifecycle states like "Archived").
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Board {
    pub id: i64,
    pub rev: i64,
    pub slug: String,
    pub name: String,
    pub columns: Vec<Column>,
    pub archived: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Link {
    pub id: i64,
    pub item_id: i64,
    pub rev: i64,
    pub kind: String,
    #[serde(rename = "ref")]
    pub reference: Value,
    pub url: String,
    pub label: Option<String>,
    pub created_at: String,
    /// Slack only: the channel's display name, when known (see `brd channel`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SlackChannel {
    pub channel: String,
    pub name: Option<String>,
    pub links: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Item {
    pub id: i64,
    pub rev: i64,
    pub board_id: i64,
    pub title: String,
    pub description: String,
    pub status: String,
    pub note: String,
    pub rank: f64,
    pub deleted: bool,
    pub created_at: String,
    pub updated_at: String,
    pub updated_by: String,
    pub links: Vec<Link>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BoardWithItems {
    pub board: Board,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Change {
    pub field: String,
    pub from: Value,
    pub to: Value,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum HistoryEntry {
    Item {
        txn_id: i64,
        at: String,
        actor: String,
        rev: i64,
        changes: Vec<Change>,
    },
    Link {
        txn_id: i64,
        at: String,
        actor: String,
        action: &'static str,
        link: Link,
    },
    Board {
        txn_id: i64,
        at: String,
        actor: String,
        rev: i64,
        changes: Vec<Change>,
    },
}

impl HistoryEntry {
    pub fn txn_id(&self) -> i64 {
        match self {
            Self::Item { txn_id, .. } | Self::Link { txn_id, .. } | Self::Board { txn_id, .. } => {
                *txn_id
            }
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ActivityEntry {
    #[serde(flatten)]
    pub entry: HistoryEntry,
    pub item_id: i64,
    pub item_title: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ParsedLink {
    pub kind: String,
    #[serde(rename = "ref")]
    pub reference: Value,
    pub url: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct NewBoard {
    pub slug: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub columns: Option<Vec<Column>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct BoardPatch {
    pub base_rev: Option<i64>,
    pub slug: Option<String>,
    pub name: Option<String>,
    pub columns: Option<Vec<Column>>,
    pub archived: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct NewItem {
    pub title: String,
    pub description: Option<String>,
    pub status: Option<String>,
    pub note: Option<String>,
    #[serde(default)]
    pub links: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Move {
    pub status: String,
    #[serde(default)]
    pub before_id: Option<i64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ItemPatch {
    pub base_rev: Option<i64>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub note: Option<String>,
    pub deleted: Option<bool>,
    #[serde(rename = "move")]
    pub mv: Option<Move>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct NewLink {
    pub url: String,
    pub label: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct LinkPatch {
    pub base_rev: Option<i64>,
    pub label: Option<String>,
}

pub fn default_columns() -> Vec<Column> {
    parse_columns("todo:To do,doing:Doing,review:Review,done:Done")
}

/// Parse a CLI column spec: `key:Name,key2:Name 2:hidden` (name defaults to key).
pub fn parse_columns(spec: &str) -> Vec<Column> {
    spec.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|part| {
            let (part, hidden) = match part.strip_suffix(":hidden") {
                Some(p) => (p, true),
                None => (part, false),
            };
            let (key, name) = part.split_once(':').unwrap_or((part, part));
            Column {
                key: key.trim().to_string(),
                name: name.trim().to_string(),
                color: None,
                wip_limit: None,
                hidden,
            }
        })
        .collect()
}
