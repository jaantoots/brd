//! API shapes (see DESIGN.md "HTTP API") and link display text. Shared by the store, server,
//! CLI and web UI.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SlackChannel {
    pub channel: String,
    pub name: Option<String>,
    pub links: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardWithItems {
    pub board: Board,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub field: String,
    pub from: Value,
    pub to: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkAction {
    Added,
    Removed,
    Updated,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
        action: LinkAction,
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActivityEntry {
    #[serde(flatten)]
    pub entry: HistoryEntry,
    pub item_id: i64,
    pub item_title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParsedLink {
    pub kind: String,
    #[serde(rename = "ref")]
    pub reference: Value,
    pub url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NewBoard {
    pub slug: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub columns: Option<Vec<Column>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BoardPatch {
    pub base_rev: Option<i64>,
    pub slug: Option<String>,
    pub name: Option<String>,
    pub columns: Option<Vec<Column>>,
    pub archived: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NewItem {
    pub title: String,
    pub description: Option<String>,
    pub status: Option<String>,
    pub note: Option<String>,
    #[serde(default)]
    pub links: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Move {
    pub status: String,
    #[serde(default)]
    pub before_id: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ItemPatch {
    pub base_rev: Option<i64>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub note: Option<String>,
    pub deleted: Option<bool>,
    #[serde(rename = "move")]
    pub mv: Option<Move>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NewLink {
    pub url: String,
    pub label: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LinkPatch {
    pub base_rev: Option<i64>,
    pub label: Option<String>,
}

impl Link {
    /// Full display text: the user's label, else text derived from the reference.
    pub fn text(&self) -> String {
        match &self.label {
            Some(l) if !l.is_empty() => l.clone(),
            _ => self.derived_text(),
        }
    }

    pub fn derived_text(&self) -> String {
        link_text(
            &self.kind,
            &self.reference,
            &self.url,
            self.channel_name.as_deref(),
        )
    }

    /// Short chip text for board cards and `brd ls`.
    pub fn short_text(&self) -> String {
        let r = &self.reference;
        match self.kind.as_str() {
            "jira" => str_field(r, "key").to_string(),
            "github_pr" => format!("{}#{}", str_field(r, "repo"), pr_number(r)),
            // A numeric id is opaque: name the resource instead (short IDs read fine).
            "sentry" => {
                let id = str_field(r, "id");
                if id.bytes().all(|b| b.is_ascii_digit()) {
                    str_field(r, "resource").to_string()
                } else {
                    id.to_string()
                }
            }
            "slack" => match &self.channel_name {
                Some(name) => format!("#{name}"),
                None if r.get("thread_ts").is_some() => "thread".into(),
                None => "msg".into(),
            },
            _ => Url::parse(&self.url)
                .ok()
                .and_then(|u| host(&u))
                .map(|h| h.strip_prefix("www.").unwrap_or(&h).to_string())
                .unwrap_or_else(|| "link".into()),
        }
    }
}

impl ParsedLink {
    pub fn text(&self) -> String {
        link_text(&self.kind, &self.reference, &self.url, None)
    }
}

fn link_text(kind: &str, r: &Value, url: &str, channel_name: Option<&str>) -> String {
    match kind {
        "slack" => {
            let what = if r.get("thread_ts").is_some() {
                "thread"
            } else {
                "message"
            };
            match channel_name {
                Some(name) => format!("Slack {what} in #{name}"),
                None => format!("Slack {what} in {}", str_field(r, "channel")),
            }
        }
        "jira" => str_field(r, "key").to_string(),
        "github_pr" => format!(
            "{}/{}#{}",
            str_field(r, "owner"),
            str_field(r, "repo"),
            pr_number(r)
        ),
        "sentry" => format!("Sentry {} {}", str_field(r, "resource"), str_field(r, "id")),
        _ => {
            let Some((u, host)) = Url::parse(url).ok().and_then(|u| host(&u).map(|h| (u, h)))
            else {
                return url.to_string();
            };
            let s = host + if u.path() == "/" { "" } else { u.path() };
            if s.chars().count() > 48 {
                s.chars().take(47).chain(['…']).collect()
            } else {
                s
            }
        }
    }
}

/// Host with any non-default port.
fn host(u: &Url) -> Option<String> {
    let h = u.host_str()?;
    Some(match u.port() {
        Some(p) => format!("{h}:{p}"),
        None => h.to_string(),
    })
}

pub fn str_field<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("?")
}

pub fn pr_number(r: &Value) -> u64 {
    r.get("number").and_then(Value::as_u64).unwrap_or(0)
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn link(kind: &str, reference: Value, url: &str) -> Link {
        Link {
            id: 1,
            item_id: 1,
            rev: 1,
            kind: kind.into(),
            reference,
            url: url.into(),
            label: None,
            created_at: String::new(),
            channel_name: None,
        }
    }

    #[test]
    fn link_display_text() {
        let pr = link(
            "github_pr",
            json!({"owner": "o", "repo": "r", "number": 4}),
            "",
        );
        assert_eq!((pr.text(), pr.short_text()), ("o/r#4".into(), "r#4".into()));

        let mut slack = link("slack", json!({"channel": "C1", "thread_ts": "1.2"}), "");
        assert_eq!(slack.text(), "Slack thread in C1");
        assert_eq!(slack.short_text(), "thread");
        slack.channel_name = Some("ops".into());
        assert_eq!(slack.text(), "Slack thread in #ops");
        assert_eq!(slack.short_text(), "#ops");
        slack.label = Some("the plan".into());
        assert_eq!(slack.text(), "the plan");
        assert_eq!(slack.derived_text(), "Slack thread in #ops");

        let sentry = |id: &str| link("sentry", json!({"resource": "issue", "id": id}), "");
        assert_eq!(sentry("123").short_text(), "issue");
        assert_eq!(sentry("APP-2SJ").short_text(), "APP-2SJ");

        let web = link("url", json!({}), "https://www.example.com:8443/a/b");
        assert_eq!(web.text(), "www.example.com:8443/a/b");
        assert_eq!(web.short_text(), "example.com:8443");
        let long = link(
            "url",
            json!({}),
            &format!("https://e.com/{}", "x".repeat(60)),
        );
        assert_eq!(long.text().chars().count(), 48);
    }

    #[test]
    fn activity_round_trips() {
        let e = ActivityEntry {
            entry: HistoryEntry::Link {
                txn_id: 7,
                at: "t".into(),
                actor: "a".into(),
                action: LinkAction::Removed,
                link: link("jira", json!({"key": "A-1"}), "u"),
            },
            item_id: 3,
            item_title: "T".into(),
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(
            (&v["type"], &v["action"]),
            (&json!("link"), &json!("removed"))
        );
        assert_eq!(serde_json::from_value::<ActivityEntry>(v).unwrap(), e);
    }
}
