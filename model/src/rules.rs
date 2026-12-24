//! How a team's docs, tickets and PRs fit together, as its docs repo states it in `tracks.toml`.
//! Other tools read the same file, so nothing here is brd's own choice.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, de::Error};

use crate::*;

/// Without a file: no stages and no checks.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Rules {
    #[serde(default)]
    pub docs: DocRules,
    #[serde(default)]
    pub jira: JiraRules,
    #[serde(default)]
    pub pull_requests: PrRules,
    pub approval: Option<Approval>,
    #[serde(default, rename = "check")]
    pub checks: Vec<Check>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocRules {
    /// The directories docs live in, in the order work goes through them.
    pub stages: Vec<String>,
    /// The frontmatter field with the ticket's key.
    pub ticket: String,
    /// The frontmatter field with the priority.
    pub priority: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JiraRules {
    pub project: Option<String>,
    /// On every ticket that belongs here.
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct PrRules {
    pub ticket_from: Vec<TicketFrom>,
}

impl Default for PrRules {
    fn default() -> Self {
        Self {
            ticket_from: vec![TicketFrom::Title, TicketFrom::Stack],
        }
    }
}

/// Where a PR's ticket comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TicketFrom {
    Title,
    Branch,
    /// The PR it is based on.
    Stack,
}

/// How a PR shows that its author has settled the intent, so that it only needs a human approval.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub label: String,
    /// By repo; one that isn't here shows nothing.
    pub repos: BTreeMap<String, Shows>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Shows {
    /// It has the label.
    Label,
    /// It is out of draft.
    OutOfDraft,
    /// It needs no approval.
    None,
}

/// Something that should hold of a ticket. It states one of `ticket`, `status`, `priority`, `title`
/// and `description`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    /// In words, shown wherever it doesn't hold.
    pub rule: String,
    /// A stage, `doc` for any of them, or `started-epic`.
    pub on: String,
    pub ticket: Option<Required>,
    /// The statuses the ticket may have.
    #[serde(default, deserialize_with = "phases")]
    pub status: Vec<Phase>,
    /// The status to offer when it has none of them.
    #[serde(default, deserialize_with = "phase")]
    pub set: Option<Phase>,
    pub priority: Option<Follows>,
    pub title: Option<Follows>,
    pub description: Option<Follows>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Required {
    Required,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Follows {
    Doc,
}

fn named<E: Error>(s: &str) -> Result<Phase, E> {
    Phase::parse(s).ok_or_else(|| E::custom(format!("'{s}' is not a status brd knows")))
}

fn phases<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Phase>, D::Error> {
    let all = Vec::<String>::deserialize(d)?;
    all.iter().map(|s| named(s)).collect()
}

fn phase<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Phase>, D::Error> {
    named(&String::deserialize(d)?).map(Some)
}

impl Rules {
    /// What reading each part can't tell: whether the parts fit.
    pub fn valid(self) -> Result<Self, String> {
        let word =
            |s: &str| !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || "-_".contains(c));
        for s in &self.docs.stages {
            if !word(s) || ["doc", "started-epic"].contains(&s.as_str()) {
                return Err(format!("stage '{s}' is not the name of a directory"));
            }
        }
        if self.docs.stages.is_empty() {
            return Err("docs.stages is empty".into());
        }
        let fields = [&self.docs.ticket, &self.docs.priority];
        if fields[0] == fields[1] || !fields.iter().all(|f| word(f)) {
            return Err("docs.ticket and docs.priority are two fields, one word each".into());
        }
        // It goes into a search of Jira's.
        if let Some(l) = self.jira.label.as_deref().filter(|l| !word(l)) {
            return Err(format!("jira.label '{l}' is not one word"));
        }
        let project = |p: &&str| !is_ticket_key(&format!("{p}-1"));
        if let Some(p) = self.jira.project.as_deref().filter(project) {
            return Err(format!("jira.project '{p}' is not a project's key"));
        }
        if self
            .approval
            .as_ref()
            .is_some_and(|a| a.label.trim().is_empty())
        {
            return Err("approval.label is empty".into());
        }
        for c in &self.checks {
            let known = ["doc", "started-epic"].contains(&c.on.as_str());
            let says = [
                c.ticket.is_some(),
                !c.status.is_empty(),
                c.priority.is_some(),
                c.title.is_some(),
                c.description.is_some(),
            ];
            if !known && !self.docs.stages.contains(&c.on) {
                return Err(format!(
                    "check “{}” is on '{}', which is no stage",
                    c.rule, c.on
                ));
            }
            if says.into_iter().filter(|s| *s).count() != 1 {
                return Err(format!(
                    "check “{}” should state one of ticket, status, priority, title and description",
                    c.rule
                ));
            }
            if c.set.is_some_and(|s| !c.status.contains(&s)) {
                return Err(format!("check “{}” sets a status it doesn't allow", c.rule));
            }
        }
        Ok(self)
    }

    /// The check that a doc in this stage has a ticket, which is what makes it open work.
    pub fn needs_ticket(&self, stage: &str) -> Option<&Check> {
        (self.checks.iter()).find(|c| c.ticket.is_some() && (c.on == stage || c.on == "doc"))
    }

    /// How this repo's PRs show that they wait for an approval.
    pub fn shows(&self, repo: &str) -> Option<Shows> {
        self.approval.as_ref()?.repos.get(repo).copied()
    }

    /// The first key of the project that a title or branch names, wherever it does.
    pub fn key_in(&self, text: &str) -> Option<String> {
        let text = text.to_ascii_uppercase();
        let start = format!("{}-", self.jira.project.as_deref()?.to_ascii_uppercase());
        let inside = |c: char| c.is_alphanumeric() || c == '_';
        text.match_indices(&start).find_map(|(i, _)| {
            let rest = &text[i + start.len()..];
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            let whole =
                digits > 0 && !text[..i].ends_with(inside) && !rest[digits..].starts_with(inside);
            whole.then(|| format!("{start}{}", &rest[..digits]))
        })
    }

    /// What a board leaves for its docs repo to say.
    pub fn fill(&self, sources: &mut Sources) {
        let (true, Some(j)) = (sources.docs.is_some(), &mut sources.jira) else {
            return;
        };
        j.project = j.project.take().or_else(|| self.jira.project.clone());
        if let Some(label) = &self.jira.label {
            if j.labels.is_empty() {
                j.labels = vec![label.clone()];
            }
            j.jql.get_or_insert_with(|| {
                format!("labels = \"{label}\" AND (statusCategory != Done OR resolved >= -14d)")
            });
        }
    }
}
