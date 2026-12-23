//! Links as stored, and their display text.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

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
}
