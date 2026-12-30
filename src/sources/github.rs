//! GitHub, GraphQL. Of an item, what is written is a label on a PR and whether it is a draft; what you
//! say in a review goes through `review::talk`.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use serde_json::{Value, json};

use super::jira::Failed;
use super::{Result, agent, in_parallel};
use crate::creds;
use brd_model::*;

pub struct Github {
    api: String,
    token: String,
    http: ureq::Agent,
}

/// A search finds PRs; it is too slow to also read them.
const FOUND: &str = "...on PullRequest{number updatedAt state repository{name owner{login}}}";
const PR: &str = "fragment P on PullRequest{number title url state isDraft updatedAt mergeable \
    reviewDecision baseRefName headRefName headRefOid additions deletions author{login} \
    repository{name owner{login} defaultBranchRef{name}} \
    commits(last:1){nodes{commit{authoredDate statusCheckRollup{state}}}} labels(first:100){nodes{name}} \
    labelled:timelineItems(last:50,itemTypes:[LABELED_EVENT]){nodes{...on LabeledEvent{ \
    createdAt actor{login} label{name}}}} \
    reviewThreads(first:100){nodes{isResolved}} \
    latestReviews(first:10){nodes{author{login}}} \
    reviewRequests(first:10){nodes{requestedReviewer{...on User{login}}}}}";

impl Github {
    pub fn new() -> Result<Self> {
        // Debug builds can be pointed at a local stand-in, which never sees the real token.
        let fake = std::env::var("BRD_GITHUB_URL")
            .ok()
            .filter(|u| cfg!(debug_assertions) && u.starts_with("http://127.0.0.1:"));
        if let Some(api) = fake {
            return Ok(Self {
                api,
                token: "dev".into(),
                http: agent(),
            });
        }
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
            api: "https://api.github.com".into(),
            token,
            http: agent(),
        })
    }

    fn ask(&self, q: &str) -> Result<Value> {
        let mut res = self
            .http
            .post(format!("{}/graphql", self.api))
            .header("Authorization", &format!("Bearer {}", self.token))
            .header("User-Agent", "brd")
            .send_json(json!({ "query": q }))
            .map_err(|e| format!("GitHub: {e}"))?;
        let status = res.status().as_u16();
        (res.body_mut().read_json()).map_err(|_| format!("GitHub: {status}"))
    }

    fn why(v: &Value) -> String {
        let why = v["errors"][0]["message"].as_str().or(v["message"].as_str());
        format!("GitHub: {}", why.unwrap_or("no data in the answer"))
    }

    pub fn query(&self, q: &str) -> Result<Value> {
        let mut v = self.ask(q)?;
        if v["data"].is_object() {
            // A PR that can't be read comes back null beside an error; the rest is good.
            return Ok(v["data"].take());
        }
        Err(Self::why(&v))
    }

    /// Run a mutation. One that is refused comes back with data too, so any error counts.
    pub fn mutate(&self, q: &str) -> std::result::Result<Value, Failed> {
        let mut v = (self.ask(&format!("mutation{{{q}}}"))).map_err(Failed::Lost)?;
        match v["errors"].is_null() && v["data"].is_object() {
            true => Ok(v["data"].take()),
            false => Err(Failed::Refused(Self::why(&v))),
        }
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

    pub fn one(&self, id: &PrId) -> Result<Pr> {
        let found = self.read(std::slice::from_ref(id))?.pop();
        (found.map(|(p, _)| p)).ok_or_else(|| format!("GitHub has no {}", id.short()))
    }

    /// A PR as it is now, and the commit that GitHub compares its head with.
    pub fn open(&self, id: &PrId) -> Result<(Pr, String)> {
        let v = self.query(&format!(
            "query{{repository(owner:{},name:{}){{pullRequest(number:{}){{...P baseRefOid}}}}}} {PR}",
            json!(id.owner),
            json!(id.repo),
            id.number
        ))?;
        let n = &v["repository"]["pullRequest"];
        let pr = pr(n).ok_or_else(|| format!("GitHub has no {}", id.short()))?;
        let base = n["baseRefOid"].as_str().unwrap_or_default();
        let mut res = (self.http)
            .get(format!(
                "{}/repos/{}/{}/compare/{base}...{}?per_page=1",
                self.api, id.owner, id.repo, pr.head_sha
            ))
            .header("Authorization", &format!("Bearer {}", self.token))
            .header("User-Agent", "brd")
            .call()
            .map_err(|e| format!("GitHub: {e}"))?;
        let status = res.status().as_u16();
        let v: Value = res.body_mut().read_json().unwrap_or_default();
        match v["merge_base_commit"]["sha"].as_str() {
            // Merged as it was: compared with itself it would look empty, and so reviewed.
            Some(sha) if sha == pr.head_sha => Err(format!("{} is all in its base", id.short())),
            Some(sha) => Ok((pr, sha.into())),
            None => Err(format!(
                "GitHub: {status} {}",
                v["message"]
                    .as_str()
                    .unwrap_or("cannot compare it with its base")
            )),
        }
    }

    /// Put a label on a PR or take it off.
    pub fn label(&self, id: &PrId, l: &Labelling) -> std::result::Result<(), Failed> {
        let at = format!(
            "{}/repos/{}/{}/issues/{}/labels",
            self.api, id.owner, id.repo, id.number
        );
        let auth = format!("Bearer {}", self.token);
        let sent = if l.on {
            (self.http.post(at))
                .header("Authorization", &auth)
                .header("User-Agent", "brd")
                .send_json(json!({"labels": [l.name]}))
        } else {
            let name: String = url::form_urlencoded::byte_serialize(l.name.as_bytes()).collect();
            (self
                .http
                .delete(format!("{at}/{}", name.replace('+', "%20"))))
            .header("Authorization", &auth)
            .header("User-Agent", "brd")
            .call()
        };
        let mut res = sent.map_err(|e| Failed::Lost(format!("GitHub: {e}")))?;
        if res.status().is_success() {
            return Ok(());
        }
        let status = res.status().as_u16();
        let why: Value = res.body_mut().read_json().unwrap_or_default();
        let why = format!(
            "GitHub: {status} {}",
            why["message"].as_str().unwrap_or_default()
        );
        Err(match status {
            500.. => Failed::Lost(why),
            _ => Failed::Refused(why),
        })
    }

    /// Make a PR a draft, or take it out of draft. REST can't.
    pub fn draft(&self, id: &PrId, on: bool) -> std::result::Result<(), Failed> {
        let v = self.query(&format!(
            "query{{repository(owner:{},name:{}){{pullRequest(number:{}){{id}}}}}}",
            json!(id.owner),
            json!(id.repo),
            id.number
        ));
        let v = v.map_err(Failed::Refused)?;
        let node = &v["repository"]["pullRequest"]["id"];
        if !node.is_string() {
            return Err(Failed::Refused(format!("GitHub has no {}", id.short())));
        }
        let to = match on {
            true => "convertPullRequestToDraft",
            false => "markPullRequestReadyForReview",
        };
        self.mutate(&format!(
            "{to}(input:{{pullRequestId:{node}}}){{clientMutationId}}"
        ))
        .map(drop)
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

fn labels(n: &Value) -> Vec<Label> {
    let nodes = |v: &Value| v["nodes"].as_array().cloned().unwrap_or_default();
    let events = nodes(&n["labelled"]);
    (nodes(&n["labels"]).iter())
        .filter_map(|l| l["name"].as_str())
        .map(|name| {
            let last = events.iter().rfind(|e| e["label"]["name"] == name);
            Label {
                name: name.into(),
                at: last.map(|e| millis(&e["createdAt"])),
                by: last.and_then(|e| e["actor"]["login"].as_str().map(String::from)),
            }
        })
        .collect()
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
        head_sha: s(&n["headRefOid"]),
        reviewers: logins(&n["latestReviews"], "author"),
        requested: logins(&n["reviewRequests"], "requestedReviewer"),
        additions: n["additions"].as_u64().unwrap_or(0) as u32,
        deletions: n["deletions"].as_u64().unwrap_or(0) as u32,
        labels: labels(n),
        written_at: millis(&n["commits"]["nodes"][0]["commit"]["authoredDate"]),
        updated_at: millis(&n["updatedAt"]),
        owner: id.owner,
        repo: id.repo,
        number: id.number,
    })
}
