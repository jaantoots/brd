//! What is said about a PR on GitHub: read in one query, and written as you ask for it.

use brd_model::PrId;
use brd_model::review::*;
use serde_json::{Value, json};

use super::html;
use crate::sources::github::Github;

type Result<T> = std::result::Result<T, String>;

const TALK: &str = "id headRefOid bodyHTML author{login} \
    comments(last:100){nodes{author{login} bodyHTML createdAt url isMinimized minimizedReason}} \
    reviews(last:100){nodes{id author{login} state bodyHTML submittedAt url isMinimized \
    minimizedReason comments{totalCount}}} \
    commits(last:1){nodes{commit{statusCheckRollup{contexts(first:100){nodes{__typename \
    ...on CheckRun{name status conclusion detailsUrl isRequired(pullRequestNumber:$n) \
    checkSuite{workflowRun{runNumber event workflow{name}}}} \
    ...on StatusContext{context state targetUrl isRequired(pullRequestNumber:$n)}}}}}}} \
    reviewThreads(first:100){...T}";
const THREADS: &str = "fragment T on PullRequestReviewThreadConnection{pageInfo{hasNextPage endCursor} \
    nodes{id path line diffSide isResolved \
    comments(first:100){nodes{author{login} bodyHTML bodyText createdAt url state isMinimized \
    minimizedReason}}}}";

/// The PR as GitHub has it, and your login.
fn fetch(api: &Github, id: &PrId, what: &str) -> Result<(Value, String)> {
    let mut v = api.query(&format!(
        "query{{viewer{{login}} repository(owner:{},name:{}){{pullRequest(number:{}){{{what}}}}}}} {fragment}",
        json!(id.owner),
        json!(id.repo),
        id.number,
        what = what.replace("$n", &id.number.to_string()),
        fragment = if what.contains("...T") { THREADS } else { "" }
    ))?;
    let me = text(&v["viewer"]["login"]);
    match v["repository"]["pullRequest"].take() {
        Value::Null => Err(format!("GitHub has no {}", id.short())),
        pr => Ok((pr, me)),
    }
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().into()
}

fn nodes(v: &Value) -> impl Iterator<Item = &Value> {
    v["nodes"].as_array().into_iter().flatten()
}

/// Your review that isn't submitted.
fn pending<'a>(pr: &'a Value, me: &str) -> Option<&'a Value> {
    nodes(&pr["reviews"]).find(|r| r["state"] == "PENDING" && r["author"]["login"] == me)
}

fn talk(pr: &Value, me: &str) -> Talk {
    let by = |v: &Value| v["author"]["login"].as_str().unwrap_or("ghost").to_string();
    let body = |v: &Value| html::clean(v["bodyHTML"].as_str().unwrap_or_default());
    let minimized = |v: &Value| {
        let why = v["minimizedReason"].as_str().unwrap_or("minimized");
        (v["isMinimized"] == true).then(|| why.to_lowercase().replace('_', " "))
    };
    let comments = nodes(&pr["comments"]).map(|c| Said {
        by: by(c),
        at: text(&c["createdAt"]),
        url: text(&c["url"]),
        body: body(c),
        verdict: None,
        minimized: minimized(c),
    });
    let reviews = nodes(&pr["reviews"]).filter_map(|r| {
        let verdict = match r["state"].as_str()? {
            "APPROVED" => Verdict::Approve,
            "CHANGES_REQUESTED" => Verdict::Changes,
            // One without words only holds the threads.
            "COMMENTED" if r["bodyHTML"] != "" => Verdict::Comment,
            _ => return None,
        };
        Some(Said {
            by: by(r),
            at: text(&r["submittedAt"]),
            url: text(&r["url"]),
            body: body(r),
            verdict: Some(verdict),
            minimized: minimized(r),
        })
    });
    let mut said: Vec<Said> = comments.chain(reviews).collect();
    // The newest is what you came for. A thread is read from its start.
    said.sort_by(|a, b| b.at.cmp(&a.at));
    let threads = nodes(&pr["reviewThreads"]).map(|t| Thread {
        id: text(&t["id"]),
        path: text(&t["path"]),
        side: match t["diffSide"].as_str() {
            Some("LEFT") => Side::Old,
            _ => Side::New,
        },
        line: t["line"].as_u64().map(|n| n as u32),
        resolved: t["isResolved"] == true,
        gist: gist(&t["comments"]["nodes"][0]["bodyText"]),
        comments: nodes(&t["comments"])
            .map(|c| Remark {
                by: by(c),
                at: text(&c["createdAt"]),
                url: text(&c["url"]),
                body: body(c),
                minimized: minimized(c),
                pending: c["state"] == "PENDING",
            })
            .collect(),
    });
    Talk {
        head_sha: text(&pr["headRefOid"]),
        mine: by(pr) == me,
        body: body(pr),
        said,
        threads: threads.collect(),
        checks: checks(&pr["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["contexts"]),
        pending: pending(pr, me)
            .map(|r| r["comments"]["totalCount"].as_u64().unwrap_or_default() as u32),
    }
}

/// How it begins, in a line.
fn gist(words: &Value) -> String {
    let says: Vec<&str> = words
        .as_str()
        .unwrap_or_default()
        .split_whitespace()
        .collect();
    let says = says.join(" ");
    match says.char_indices().nth(120) {
        Some((i, _)) => format!("{}…", &says[..i]),
        None => says,
    }
}

fn checks(all: &Value) -> Vec<Check> {
    // GitHub also lists the runs that a newer run of the workflow replaced, often by cancelling them.
    let replaced = |c: &Value| {
        let old = &c["checkSuite"]["workflowRun"];
        nodes(all).any(|d| {
            let new = &d["checkSuite"]["workflowRun"];
            d["name"] == c["name"]
                && new["workflow"] == old["workflow"]
                && new["event"] == old["event"]
                && new["runNumber"].as_u64() > old["runNumber"].as_u64()
        })
    };
    let mut out: Vec<Check> = nodes(all)
        .filter(|c| !replaced(c))
        .map(|c| {
            let s = |k: &str| c[k].as_str().unwrap_or_default();
            let run = c["__typename"] == "CheckRun";
            let state = match (s("status"), s("conclusion"), s("state")) {
                ("COMPLETED", "SUCCESS", _) | (_, _, "SUCCESS") => CheckState::Passed,
                ("COMPLETED", "SKIPPED" | "NEUTRAL" | "STALE", _) => CheckState::Skipped,
                ("COMPLETED", "CANCELLED", _) => CheckState::Cancelled,
                ("COMPLETED", ..) | (_, _, "FAILURE" | "ERROR") => CheckState::Failed,
                _ => CheckState::Running,
            };
            let workflow = c["checkSuite"]["workflowRun"]["workflow"]["name"].as_str();
            Check {
                name: match workflow {
                    Some(w) => format!("{w} / {}", s("name")),
                    None => s(if run { "name" } else { "context" }).into(),
                },
                state,
                url: s(if run { "detailsUrl" } else { "targetUrl" }).into(),
                required: c["isRequired"] == true,
            }
        })
        .collect();
    out.sort_by(|a, b| (a.state, !a.required, &a.name).cmp(&(b.state, !b.required, &b.name)));
    out
}

pub fn read(id: &PrId) -> Result<Talk> {
    let api = Github::new()?;
    let (mut pr, me) = fetch(&api, id, TALK)?;
    let mut page = pr["reviewThreads"]["pageInfo"].take();
    while page["hasNextPage"] == true {
        let next = format!(
            "headRefOid reviewThreads(first:100,after:{}){{...T}}",
            page["endCursor"]
        );
        let (mut more, _) = fetch(&api, id, &next)?;
        if more["headRefOid"] != pr["headRefOid"] {
            return Err("it was pushed to while its threads were read".into());
        }
        let more = &mut more["reviewThreads"];
        page = more["pageInfo"].take();
        if let (Some(all), Some(new)) = (
            pr["reviewThreads"]["nodes"].as_array_mut(),
            more["nodes"].as_array_mut(),
        ) {
            all.append(new);
        }
    }
    Ok(talk(&pr, &me))
}

const DONE: &str = "{clientMutationId}";

/// An error means that nothing was said. What follows it may be missing.
pub fn say(id: &PrId, what: &Say) -> Result<Option<Talk>> {
    let api = Github::new()?;
    let about = "id headRefOid reviews(last:100){nodes{id author{login} state}}";
    let (pr, me) = fetch(&api, id, about)?;
    let pending = pending(&pr, &me).map(|r| &r["id"]);
    api.mutate(&mutation(&pr, pending, what)?)?;
    Ok(read(id).ok())
}

fn mutation(pr: &Value, pending: Option<&Value>, what: &Say) -> Result<String> {
    let now = &pr["headRefOid"];
    let words = |body: &str| match body.trim() {
        "" => Err("nothing to say".to_string()),
        b => Ok(json!(b)),
    };
    let pr = &pr["id"];
    let verdict = |v: Verdict| match v {
        Verdict::Comment => "COMMENT",
        Verdict::Approve => "APPROVE",
        Verdict::Changes => "REQUEST_CHANGES",
    };
    Ok(match what {
        Say::Comment { body } => {
            let body = words(body)?;
            format!("addComment(input:{{subjectId:{pr},body:{body}}}){DONE}")
        }
        Say::Lines {
            at,
            body,
            in_review,
        } => {
            // The numbers are right only for the head they were read from.
            if *now != at.head {
                return Err(
                    "it was pushed to since: read it again and choose the lines anew".into(),
                );
            }
            let side = match at.side {
                Side::Old => "LEFT",
                Side::New => "RIGHT",
            };
            let from = match at.from < at.to {
                true => format!(",startLine:{},startSide:{side}", at.from),
                false => String::new(),
            };
            let thread = format!(
                "path:{},body:{},line:{},side:{side}{from}",
                json!(at.path),
                words(body)?,
                at.to
            );
            match (in_review, pending) {
                (true, Some(review)) => format!(
                    "addPullRequestReviewThread(input:{{pullRequestReviewId:{review},{thread}}}){DONE}"
                ),
                // A review without a verdict stays pending; with one it is out at once, which is
                // how GitHub posts a single comment.
                (keep, _) => {
                    let event = if *keep { "" } else { "event:COMMENT," };
                    format!(
                        "addPullRequestReview(input:{{pullRequestId:{pr},commitOID:{now},{event}threads:[{{{thread}}}]}}){DONE}"
                    )
                }
            }
        }
        Say::Reply { thread, body } => {
            // With a review pending GitHub takes a reply only as part of it.
            let review = pending.map(|r| format!(",pullRequestReviewId:{r}"));
            format!(
                "addPullRequestReviewThreadReply(input:{{pullRequestReviewThreadId:{},body:{}{}}}){DONE}",
                json!(thread),
                words(body)?,
                review.unwrap_or_default()
            )
        }
        Say::Resolve { thread, on } => {
            let act = if *on { "resolve" } else { "unresolve" };
            format!(
                "{act}ReviewThread(input:{{threadId:{}}}){DONE}",
                json!(thread)
            )
        }
        Say::Submit {
            verdict: v,
            body,
            head,
        } => {
            if *now != *head {
                return Err("it was pushed to since: read it again first".into());
            }
            let event = verdict(*v);
            let body = match (v, pending) {
                (Verdict::Approve, _) | (_, Some(_)) => json!(body.trim()),
                _ => words(body)?,
            };
            match pending {
                Some(review) => format!(
                    "submitPullRequestReview(input:{{pullRequestReviewId:{review},event:{event},body:{body}}}){DONE}"
                ),
                None => format!(
                    "addPullRequestReview(input:{{pullRequestId:{pr},commitOID:{now},event:{event},body:{body}}}){DONE}"
                ),
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr() -> Value {
        json!({"id": "PR", "headRefOid": "abc", "bodyHTML": "<p>Why</p>", "author": {"login": "me"},
            "comments": {"nodes": [{"author": null, "bodyHTML": "late", "createdAt": "2", "url": "u", "isMinimized": true, "minimizedReason": "OUTDATED"}]},
            "reviews": {"nodes": [
                {"id": "R1", "author": {"login": "ana"}, "state": "APPROVED", "bodyHTML": "", "submittedAt": "1", "url": "u"},
                {"id": "R2", "author": {"login": "ana"}, "state": "COMMENTED", "bodyHTML": "", "submittedAt": "1", "url": "u"},
                {"id": "R3", "author": {"login": "me"}, "state": "PENDING", "bodyHTML": "", "comments": {"totalCount": 2}}]},
            "reviewThreads": {"nodes": [{"id": "T", "path": "a.rs", "line": 4, "diffSide": "LEFT", "isResolved": false,
                "comments": {"nodes": [{"author": {"login": "me"}, "bodyHTML": "<p>hm</p>", "bodyText": "hm\n so", "createdAt": "1", "url": "u", "state": "PENDING"}]}}]}})
    }

    #[test]
    fn talk_is_newest_first_and_leaves_out_empty_reviews() {
        let t = talk(&pr(), "me");
        let said: Vec<_> = t.said.iter().map(|s| (s.by.as_str(), s.verdict)).collect();
        assert_eq!(said, [("ghost", None), ("ana", Some(Verdict::Approve))]);
        assert_eq!(t.said[0].minimized.as_deref(), Some("outdated"));
        assert_eq!(
            (t.body.as_str(), t.threads[0].gist.as_str()),
            ("<p>Why</p>", "hm so")
        );
        assert!(t.mine && t.pending == Some(2) && t.threads[0].comments[0].pending);
        assert_eq!((t.threads[0].side, t.threads[0].line), (Side::Old, Some(4)));
    }

    #[test]
    fn what_failed_comes_first() {
        let all = json!({"nodes": [
            {"__typename": "CheckRun", "name": "lint", "status": "COMPLETED", "conclusion": "SUCCESS", "isRequired": true},
            {"__typename": "CheckRun", "name": "e2e", "status": "IN_PROGRESS", "conclusion": null},
            {"__typename": "StatusContext", "context": "deploy", "state": "ERROR", "targetUrl": "u"},
            {"__typename": "CheckRun", "name": "unit", "status": "COMPLETED", "conclusion": "TIMED_OUT", "isRequired": true,
                "checkSuite": {"workflowRun": {"workflow": {"name": "CI"}}}}]});
        let got: Vec<_> = (checks(&all).into_iter())
            .map(|c| (c.name, c.state))
            .collect();
        let want = [
            ("CI / unit", CheckState::Failed),
            ("deploy", CheckState::Failed),
            ("e2e", CheckState::Running),
            ("lint", CheckState::Passed),
        ];
        assert_eq!(got, want.map(|(n, s)| (n.to_string(), s)));
    }

    #[test]
    fn a_newer_run_replaces_a_check() {
        let check = |run: u32, event: &str, name: &str, conclusion: &str| {
            json!({"__typename": "CheckRun", "name": name, "status": "COMPLETED", "conclusion": conclusion,
                "checkSuite": {"workflowRun": {"runNumber": run, "event": event, "workflow": {"name": "CI"}}}})
        };
        let all = json!({"nodes": [
            check(8, "pull_request", "review", "SUCCESS"),
            check(7, "pull_request", "review", "CANCELLED"),
            check(7, "pull_request", "gone", "CANCELLED"),
            check(7, "push", "review", "FAILURE"),
            check(8, "pull_request", "twice", "FAILURE"),
            check(8, "pull_request", "twice", "SUCCESS")]});
        let got: Vec<_> = (checks(&all).into_iter())
            .map(|c| (c.name, c.state))
            .collect();
        let want = [
            ("CI / review", CheckState::Failed),
            ("CI / twice", CheckState::Failed),
            ("CI / gone", CheckState::Cancelled),
            ("CI / review", CheckState::Passed),
            ("CI / twice", CheckState::Passed),
        ];
        assert_eq!(got, want.map(|(n, s)| (n.to_string(), s)));
    }

    #[test]
    fn what_was_written_for_another_head_is_refused() {
        let at = |head: &str| Say::Lines {
            at: Lines {
                path: "a\"b.rs".into(),
                side: Side::New,
                from: 3,
                to: 5,
                head: head.into(),
            },
            body: "why\n\"so\"?".into(),
            in_review: false,
        };
        let pr = pr();
        assert!(mutation(&pr, None, &at("old")).is_err());
        let m = mutation(&pr, None, &at("abc")).unwrap();
        assert!(
            m.contains(r#"event:COMMENT,threads:[{path:"a\"b.rs",body:"why\n\"so\"?","#),
            "{m}"
        );
        assert!(
            m.contains("line:5,side:RIGHT,startLine:3,startSide:RIGHT"),
            "{m}"
        );
        let approve = |head: &str| Say::Submit {
            verdict: Verdict::Approve,
            body: String::new(),
            head: head.into(),
        };
        assert!(mutation(&pr, None, &approve("old")).is_err());
        assert!(
            mutation(&pr, None, &approve("abc"))
                .unwrap()
                .contains("event:APPROVE")
        );
    }

    #[test]
    fn a_reply_joins_a_pending_review() {
        let r = Say::Reply {
            thread: "T".into(),
            body: " yes ".into(),
        };
        let id = json!("R3");
        let m = mutation(&pr(), Some(&id), &r).unwrap();
        assert!(m.contains(r#"body:"yes",pullRequestReviewId:"R3""#), "{m}");
        let empty = Say::Comment { body: " ".into() };
        assert!(mutation(&pr(), None, &empty).is_err());
    }
}
