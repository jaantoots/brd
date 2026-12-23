//! GitHub, GraphQL. Reads only.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use serde_json::{Value, json};

use super::{Result, agent, in_parallel};
use crate::creds;
use brd_model::*;

pub struct Github {
    token: String,
    http: ureq::Agent,
}

/// A search finds PRs; it is too slow to also read them.
const FOUND: &str = "...on PullRequest{number updatedAt state repository{name owner{login}}}";
const PR: &str = "fragment P on PullRequest{number title url state isDraft updatedAt mergeable \
    reviewDecision baseRefName headRefName additions deletions author{login} \
    repository{name owner{login} defaultBranchRef{name}} \
    commits(last:1){nodes{commit{statusCheckRollup{state}}}} \
    reviewThreads(first:100){nodes{isResolved}} \
    latestReviews(first:10){nodes{author{login}}} \
    reviewRequests(first:10){nodes{requestedReviewer{...on User{login}}}}}";

impl Github {
    pub fn new() -> Result<Self> {
        // `gh auth token` reads the keychain; once per process is enough.
        static TOKEN: OnceLock<String> = OnceLock::new();
        let token = match TOKEN.get() {
            Some(t) => t.clone(),
            None => {
                let t = creds::github()?;
                TOKEN.get_or_init(|| t).clone()
            }
        };
        Ok(Self {
            token,
            http: agent(),
        })
    }

    fn query(&self, q: &str) -> Result<Value> {
        let mut res = self
            .http
            .post("https://api.github.com/graphql")
            .header("Authorization", &format!("Bearer {}", self.token))
            .header("User-Agent", "brd")
            .send_json(json!({ "query": q }))
            .map_err(|e| format!("GitHub: {e}"))?;
        let status = res.status().as_u16();
        let v: Value = res
            .body_mut()
            .read_json()
            .map_err(|_| format!("GitHub: {status}"))?;
        if v["data"].is_object() {
            // A PR that can't be read comes back null beside an error; the rest is good.
            return Ok(v["data"].clone());
        }
        let why = v["errors"][0]["message"].as_str().or(v["message"].as_str());
        Err(format!(
            "GitHub: {}",
            why.unwrap_or("no data in the answer")
        ))
    }

    /// Your login, and every PR worth reading: your open ones and recent ones, and `wanted`.
    /// `known` maps a PR to when it last changed and whether it was open; one that is over and
    /// hasn't changed is not read again.
    pub fn fetch(
        &self,
        org: Option<&str>,
        since: &str,
        wanted: &HashSet<PrId>,
        known: &HashMap<String, (String, bool)>,
    ) -> Result<(String, Vec<Pr>, HashSet<PrId>)> {
        let mut searches = vec![];
        if let Some(org) = org {
            searches = vec![
                format!("org:{org} is:pr is:open author:@me"),
                format!("org:{org} is:pr is:open review-requested:@me"),
                format!("org:{org} is:pr is:closed author:@me updated:>={since}"),
            ];
        }
        let found = in_parallel(&searches, 1, |q| self.search(&q[0]))?;
        let mut read: HashSet<PrId> = wanted
            .iter()
            .filter(|id| known.get(&id.key()).is_none_or(|(_, open)| *open))
            .cloned()
            .collect();
        for (id, updated, open) in found {
            if open
                || known
                    .get(&id.key())
                    .is_none_or(|(at, was)| *was || *at != updated)
            {
                read.insert(id);
            }
        }
        let mut read: Vec<PrId> = read.into_iter().collect();
        read.sort();
        let found = in_parallel(&read, 20, |ids| self.read(ids))?;
        let unsure = (found.iter().filter(|(_, sure)| !sure))
            .map(|(p, _)| p.id())
            .collect();
        let prs = found.into_iter().map(|(p, _)| p).collect();
        let me = self.query("query{viewer{login}}")?;
        let login = me["viewer"]["login"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        Ok((login, prs, unsure))
    }

    fn search(&self, q: &str) -> Result<Vec<(PrId, String, bool)>> {
        let mut out = vec![];
        let mut after = String::new();
        loop {
            let v = self.query(&format!(
                "query{{search(query:{},type:ISSUE,first:100{after}){{pageInfo{{hasNextPage endCursor}} nodes{{{FOUND}}}}}}}",
                json!(q)
            ))?;
            let s = &v["search"];
            for n in s["nodes"].as_array().into_iter().flatten() {
                if let Some(id) = pr_id(n) {
                    out.push((id, millis(&n["updatedAt"]), n["state"] == "OPEN"));
                }
            }
            // GitHub serves at most 1,000 results of a search.
            if s["pageInfo"]["hasNextPage"] != true || out.len() >= 1000 {
                return Ok(out);
            }
            after = format!(",after:{}", s["pageInfo"]["endCursor"]);
        }
    }

    /// PRs, each with whether GitHub knows yet if it conflicts.
    fn read(&self, ids: &[PrId]) -> Result<Vec<(Pr, bool)>> {
        let parts: String = ids
            .iter()
            .enumerate()
            .map(|(i, id)| {
                format!(
                    "p{i}:repository(owner:{},name:{}){{pullRequest(number:{}){{...P}}}} ",
                    json!(id.owner),
                    json!(id.repo),
                    id.number
                )
            })
            .collect();
        let v = self.query(&format!("query{{{parts}}} {PR}"))?;
        Ok((0..ids.len())
            .filter_map(|i| {
                let n = &v[format!("p{i}")]["pullRequest"];
                Some((pr(n)?, n["mergeable"] != "UNKNOWN"))
            })
            .collect())
    }
}

fn pr_id(n: &Value) -> Option<PrId> {
    Some(PrId {
        owner: n["repository"]["owner"]["login"].as_str()?.into(),
        repo: n["repository"]["name"].as_str()?.into(),
        number: n["number"].as_u64()?,
    })
}

/// Times here all have milliseconds, so they compare as text.
fn millis(v: &Value) -> String {
    let s = v.as_str().unwrap_or_default();
    match s.strip_suffix('Z') {
        Some(t) if !t.contains('.') => format!("{t}.000Z"),
        _ => s.into(),
    }
}

fn pr(n: &Value) -> Option<Pr> {
    let id = pr_id(n)?;
    let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let logins = |v: &Value, at: &str| -> Vec<String> {
        (v["nodes"].as_array().into_iter().flatten())
            .filter_map(|r| r[at]["login"].as_str().map(String::from))
            .collect()
    };
    let base = s(&n["baseRefName"]);
    Some(Pr {
        url: s(&n["url"]),
        title: s(&n["title"]),
        author: s(&n["author"]["login"]),
        state: match n["state"].as_str()? {
            "MERGED" => PrState::Merged,
            "CLOSED" => PrState::Closed,
            _ if n["isDraft"] == true => PrState::Draft,
            _ => PrState::Open,
        },
        ci: match n["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["state"].as_str() {
            Some("SUCCESS") => Ci::Pass,
            Some("FAILURE" | "ERROR") => Ci::Fail,
            Some(_) => Ci::Pending,
            None => Ci::None,
        },
        review: match n["reviewDecision"].as_str() {
            Some("APPROVED") => Review::Approved,
            Some("CHANGES_REQUESTED") => Review::Changes,
            Some(_) => Review::Required,
            None => Review::None,
        },
        threads: (n["reviewThreads"]["nodes"].as_array().into_iter().flatten())
            .filter(|t| t["isResolved"] == false)
            .count() as u32,
        conflict: n["mergeable"] == "CONFLICTING",
        on_default: n["repository"]["defaultBranchRef"]["name"].as_str() == Some(&base),
        base,
        head: s(&n["headRefName"]),
        reviewers: logins(&n["latestReviews"], "author"),
        requested: logins(&n["reviewRequests"], "requestedReviewer"),
        additions: n["additions"].as_u64().unwrap_or(0) as u32,
        deletions: n["deletions"].as_u64().unwrap_or(0) as u32,
        updated_at: millis(&n["updatedAt"]),
        owner: id.owner,
        repo: id.repo,
        number: id.number,
    })
}
