//! Jira Cloud, REST v3.

use serde_json::{Value, json};

use super::{Result, agent};
use crate::{adf, creds};
use brd_model::*;

pub struct Jira {
    base: String,
    site: String,
    auth: String,
    http: ureq::Agent,
}

const FIELDS: &[&str] = &[
    "summary",
    "status",
    "issuetype",
    "priority",
    "assignee",
    "parent",
    "labels",
    "updated",
    "description",
    "comment",
];

/// The issue property that says which write made a ticket.
const MARK: &str = "brd";

/// What a request came to. A refused write is certain; a lost answer is not.
pub enum Failed {
    Refused(String),
    Lost(String),
}

impl From<Failed> for String {
    fn from(f: Failed) -> Self {
        match f {
            Failed::Refused(e) | Failed::Lost(e) => e,
        }
    }
}

impl Jira {
    pub fn new(site: &str) -> Result<Self> {
        // Debug builds can be pointed at a local stand-in, which never sees the real token.
        let fake = std::env::var("BRD_JIRA_URL")
            .ok()
            .filter(|u| cfg!(debug_assertions) && u.starts_with("http://127.0.0.1:"));
        let (base, (login, token)) = match fake {
            Some(u) => (u, ("dev".into(), "dev".into())),
            None => (format!("https://{site}"), creds::jira(site)?),
        };
        Ok(Self {
            base,
            site: site.into(),
            auth: format!("Basic {}", base64(format!("{login}:{token}").as_bytes())),
            http: agent(),
        })
    }

    fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> std::result::Result<Value, Failed> {
        let req = ureq::http::Request::builder()
            .method(method)
            .uri(format!("{}{path}", self.base))
            .header("Authorization", &self.auth)
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .body(body.map(Value::to_string).unwrap_or_default())
            .map_err(|e| Failed::Refused(e.to_string()))?;
        let mut res = self
            .http
            .run(req)
            .map_err(|e| Failed::Lost(format!("Jira: {e}")))?;
        let status = res.status().as_u16();
        let text = res
            .body_mut()
            .with_config()
            .limit(64 << 20)
            .read_to_string()
            .map_err(|e| Failed::Lost(format!("Jira: {e}")))?;
        let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        match status {
            200..=299 => Ok(value),
            500.. => Err(Failed::Lost(format!("Jira: {status}{}", reasons(&value)))),
            401 => Err(Failed::Refused("Jira refused the token".into())),
            404 => Err(Failed::Refused(format!(
                "Jira: not found{}",
                reasons(&value)
            ))),
            _ => Err(Failed::Refused(format!(
                "Jira: {status}{}",
                reasons(&value)
            ))),
        }
    }

    pub fn me(&self) -> Result<Person> {
        let v = self.call("GET", "/rest/api/3/myself", None)?;
        person(&v).ok_or_else(|| "Jira didn't say who you are".into())
    }

    pub fn search(&self, jql: &str) -> Result<Vec<Ticket>> {
        let mut out = vec![];
        let mut page: Option<String> = None;
        loop {
            let mut body = json!({"jql": jql, "fields": FIELDS, "maxResults": 100});
            if let Some(p) = &page {
                body["nextPageToken"] = json!(p);
            }
            let v = self.call("POST", "/rest/api/3/search/jql", Some(&body))?;
            let issues = v["issues"]
                .as_array()
                .ok_or("Jira: no issues in the answer")?;
            out.extend(issues.iter().map(|i| self.ticket(i)));
            page = v["nextPageToken"].as_str().map(String::from);
            if page.is_none() || issues.is_empty() {
                return Ok(out);
            }
        }
    }

    /// Tickets by key. Keys that don't exist or can't be seen are left out.
    pub fn by_key(&self, keys: &[String]) -> Result<Vec<Ticket>> {
        let mut out = vec![];
        for chunk in keys.chunks(100) {
            let body = json!({"issueIdsOrKeys": chunk, "fields": FIELDS});
            let v = self.call("POST", "/rest/api/3/issue/bulkfetch", Some(&body))?;
            let issues = v["issues"]
                .as_array()
                .ok_or("Jira: no issues in the answer")?;
            out.extend(issues.iter().map(|i| self.ticket(i)));
        }
        Ok(out)
    }

    pub fn read(&self, key: &str) -> std::result::Result<Ticket, Failed> {
        let path = format!("/rest/api/3/issue/{key}?fields={}", FIELDS.join(","));
        Ok(self.ticket(&self.call("GET", &path, None)?))
    }

    pub fn write(&self, key: &str, w: &Write) -> std::result::Result<(), Failed> {
        let path = format!("/rest/api/3/issue/{key}");
        let fields = |f: Value| self.call("PUT", &path, Some(&json!({ "fields": f })));
        match w {
            Write::Status(to) => {
                let v = self.call("GET", &format!("{path}/transitions"), None)?;
                let list = v["transitions"].as_array().cloned().unwrap_or_default();
                let phase = |t: &Value| {
                    Phase::of(
                        t["to"]["name"].as_str().unwrap_or_default(),
                        t["to"]["statusCategory"]["key"]
                            .as_str()
                            .unwrap_or_default(),
                    )
                };
                let name = |t: &Value| t["to"]["name"].as_str().unwrap_or_default().to_string();
                let fits: Vec<&Value> = list.iter().filter(|t| phase(t) == *to).collect();
                // Several statuses can mean the same to brd (In Progress, Blocked): only the one
                // named so is meant.
                let t = match fits.as_slice() {
                    [one] => one,
                    many => (many.iter())
                        .find(|t| Phase::parse(&name(t)) == Some(*to))
                        .ok_or_else(|| {
                            let names: Vec<String> = list.iter().map(name).collect();
                            Failed::Refused(format!(
                                "{key} can't move to {} from here; it can to {}",
                                to.name(),
                                names.join(", ")
                            ))
                        })?,
                };
                let body = json!({"transition": {"id": t["id"]}});
                self.call("POST", &format!("{path}/transitions"), Some(&body))?;
            }
            Write::Priority(p) => _ = fields(json!({"priority": {"name": p.name()}}))?,
            Write::Assignee(p) => {
                let who = p.as_ref().map(|p| json!({"accountId": p.id}));
                fields(json!({ "assignee": who }))?;
            }
            Write::Title(t) => _ = fields(json!({ "summary": t }))?,
            Write::Description(d) => {
                fields(json!({"description": adf::from_markdown(d)}))?;
            }
            Write::Comment(c) => {
                let body = json!({"body": adf::from_message(c)});
                self.call("POST", &format!("{path}/comment"), Some(&body))?;
            }
            Write::Create(_) | Write::Label(_) | Write::Draft(_) => {
                return Err(Failed::Refused("a create has no key yet".into()));
            }
        }
        Ok(())
    }

    /// Returns the new ticket's key.
    pub fn create(
        &self,
        t: &NewTicket,
        project: &str,
        labels: &[String],
        assignee: Option<&Person>,
        marker: &str,
    ) -> std::result::Result<String, Failed> {
        let mut f = json!({
            "project": {"key": project},
            "issuetype": {"name": t.issue_type},
            "summary": t.title,
            "description": adf::from_markdown(&t.description),
            "labels": labels,
        });
        if let Some(p) = t.priority {
            f["priority"] = json!({"name": p.name()});
        }
        if let Some(p) = &t.parent {
            f["parent"] = json!({ "key": p });
        }
        if let Some(a) = assignee {
            f["assignee"] = json!({"accountId": a.id});
        }
        let mark = json!([{"key": MARK, "value": {"op": marker}}]);
        let body = json!({"fields": f, "properties": mark});
        let v = self.call("POST", "/rest/api/3/issue", Some(&body))?;
        v["key"]
            .as_str()
            .map(String::from)
            .ok_or_else(|| Failed::Lost("Jira didn't name the new ticket".into()))
    }

    /// The ticket brd created with this marker, if Jira lists it.
    pub fn created_by(&self, marker: &str) -> Result<Option<Ticket>> {
        let jql = "reporter = currentUser() AND created >= -7d ORDER BY created DESC";
        let mut page: Option<String> = None;
        loop {
            let mut body = json!({"jql": jql, "fields": ["summary"], "properties": [MARK],
                                  "maxResults": 100});
            if let Some(p) = &page {
                body["nextPageToken"] = json!(p);
            }
            let v = self.call("POST", "/rest/api/3/search/jql", Some(&body))?;
            let hit = (v["issues"].as_array().into_iter().flatten())
                .find(|i| i["properties"][MARK]["op"] == marker);
            if let Some(k) = hit.and_then(|i| i["key"].as_str()) {
                return Ok(Some(self.read(k)?));
            }
            page = v["nextPageToken"].as_str().map(String::from);
            if page.is_none() {
                return Ok(None);
            }
        }
    }

    /// Whether Jira says there is no such ticket, as opposed to not saying.
    pub fn missing(&self, key: &str) -> bool {
        matches!(self.read(key), Err(Failed::Refused(e)) if e.contains("not found"))
    }

    /// Assignable people matching `query`.
    pub fn people(&self, project: &str, query: &str) -> Result<Vec<Person>> {
        let q: String = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("project", project)
            .append_pair("query", query)
            .append_pair("maxResults", "20")
            .finish();
        let v = self.call(
            "GET",
            &format!("/rest/api/3/user/assignable/search?{q}"),
            None,
        )?;
        Ok(v.as_array()
            .into_iter()
            .flatten()
            .filter_map(person)
            .collect())
    }

    fn ticket(&self, i: &Value) -> Ticket {
        let f = &i["fields"];
        let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let key = s(&i["key"]);
        Ticket {
            url: format!("https://{}/browse/{key}", self.site),
            title: s(&f["summary"]),
            phase: Phase::of(
                f["status"]["name"].as_str().unwrap_or_default(),
                f["status"]["statusCategory"]["key"]
                    .as_str()
                    .unwrap_or_default(),
            ),
            status: s(&f["status"]["name"]),
            issue_type: s(&f["issuetype"]["name"]).to_lowercase(),
            priority: f["priority"]["name"].as_str().and_then(Priority::parse),
            assignee: person(&f["assignee"]),
            parent: f["parent"]["key"].as_str().map(|k| Parent {
                key: k.into(),
                title: s(&f["parent"]["fields"]["summary"]),
            }),
            labels: f["labels"]
                .as_array()
                .into_iter()
                .flatten()
                .map(s)
                .collect(),
            description: adf::to_markdown(&f["description"]),
            comments: f["comment"]["comments"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| Comment {
                    id: s(&c["id"]),
                    author: s(&c["author"]["displayName"]),
                    at: utc(&s(&c["created"])),
                    body: adf::to_markdown(&c["body"]),
                })
                .collect(),
            updated_at: utc(&s(&f["updated"])),
            key,
        }
    }
}

fn person(v: &Value) -> Option<Person> {
    Some(Person {
        id: v["accountId"].as_str()?.into(),
        name: v["displayName"].as_str().unwrap_or_default().into(),
    })
}

/// Jira writes offsets as `+0200`; everything here compares as UTC text.
pub fn utc(s: &str) -> String {
    chrono::DateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f%z")
        .map(|d| {
            d.to_utc()
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        })
        .unwrap_or_else(|_| s.to_string())
}

fn reasons(v: &Value) -> String {
    let mut all: Vec<String> = (v["errorMessages"].as_array().into_iter().flatten())
        .filter_map(|m| m.as_str().map(String::from))
        .collect();
    for (field, m) in v["errors"].as_object().into_iter().flatten() {
        all.push(format!("{field}: {}", m.as_str().unwrap_or("invalid")));
    }
    if all.is_empty() {
        String::new()
    } else {
        format!(" ({})", all.join("; "))
    }
}

fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = c.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - c.len()));
        for i in 0..4 {
            out.push(if i <= c.len() {
                ABC[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_pads() {
        for (s, want) in [
            ("a", "YQ=="),
            ("ab", "YWI="),
            ("abc", "YWJj"),
            ("u:p\u{ff}", "dTpww78="),
        ] {
            assert_eq!(base64(s.as_bytes()), want);
        }
    }

    #[test]
    fn times_compare_as_utc() {
        assert_eq!(
            utc("2026-12-22T21:19:04.120+0200"),
            "2026-12-22T19:19:04.120Z"
        );
    }
}
