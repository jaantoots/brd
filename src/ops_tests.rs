//! Writes against a stand-in for Jira on a local port.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write as _};
use std::net::TcpListener;
use std::sync::LazyLock;

use serde_json::{Value, json};

use super::*;

#[derive(Default)]
struct Fake {
    tickets: HashMap<String, Value>,
    /// Requests that changed something, as `METHOD path`.
    writes: Vec<String>,
    /// By PR number.
    labels: HashMap<u64, Vec<String>>,
    /// Whether PRs other than 77 are drafts, by number.
    drafts: HashMap<String, bool>,
    /// PR 503 doesn't show its label the first time it is read after being given one.
    lagging: bool,
}

static FAKE: LazyLock<Mutex<Fake>> = LazyLock::new(|| {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    // SAFETY: only these tests read or write these variables, after this initialises.
    unsafe {
        std::env::set_var(
            "BRD_JIRA_URL",
            format!("http://{}", l.local_addr().unwrap()),
        );
        std::env::set_var(
            "BRD_GITHUB_URL",
            format!("http://{}/gh", l.local_addr().unwrap()),
        );
    }
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut first = String::new();
            r.read_line(&mut first).unwrap();
            let (mut n, mut h) = (0, String::new());
            while r.read_line(&mut h).unwrap() > 2 {
                if let Some(v) = h.to_lowercase().strip_prefix("content-length:") {
                    n = v.trim().parse().unwrap();
                }
                h.clear();
            }
            let mut body = vec![0; n];
            r.read_exact(&mut body).unwrap();
            let mut w = first.split(' ');
            let (method, path) = (w.next().unwrap(), w.next().unwrap());
            let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let (status, out) = if path.starts_with("/gh/") {
                github(method, path, &body)
            } else {
                answer(method, path, &body)
            };
            let out = out.to_string();
            write!(
                s,
                "HTTP/1.1 {status} x\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}",
                out.len()
            )
            .unwrap();
        }
    });
    Mutex::default()
});

/// `LOST-*` tickets take a write but answer 502; `DEAD-*` don't take it either.
fn answer(method: &str, path: &str, body: &Value) -> (u16, Value) {
    let mut f = FAKE.lock().unwrap();
    let path = path
        .split('?')
        .next()
        .unwrap()
        .trim_start_matches("/rest/api/3");
    if method != "GET" {
        f.writes.push(format!("{method} {path}"));
    }
    let now = || {
        chrono::Utc::now()
            .format("%Y-%m-%dT%H:%M:%S%.3f+0000")
            .to_string()
    };
    if path == "/issue" {
        let n = f.tickets.keys().filter(|k| k.starts_with("NEW-")).count() + 1;
        let key = format!("NEW-{n}");
        let mut t = raw(&key, "To Do", "new");
        let title = body["fields"]["summary"].clone();
        let lost = title.as_str().unwrap().starts_with("lost");
        t["fields"]["summary"] = title;
        t["fields"]["created"] = json!(now());
        let p = &body["properties"][0];
        t["properties"] = json!({p["key"].as_str().unwrap(): p["value"]});
        f.tickets.insert(key.clone(), t);
        return if lost {
            (502, Value::Null)
        } else {
            (201, json!({ "key": key }))
        };
    }
    if path == "/search/jql" {
        let made: Vec<&Value> = f
            .tickets
            .values()
            .filter(|t| t["fields"]["created"].is_string())
            .collect();
        return (200, json!({ "issues": made }));
    }
    let mut segs = path.trim_start_matches("/issue/").split('/');
    let key = segs.next().unwrap().to_string();
    let sub = segs.next();
    let Some(t) = f.tickets.get_mut(&key) else {
        return (404, json!({"errorMessages": ["gone"]}));
    };
    if method == "GET" {
        return match sub {
            Some("transitions") => (
                200,
                json!({"transitions": [
                {"id": "4", "to": {"name": "Blocked", "statusCategory": {"key": "indeterminate"}}},
                {"id": "5", "to": {"name": "In Progress", "statusCategory": {"key": "indeterminate"}}},
                {"id": "6", "to": {"name": "Duplicate", "statusCategory": {"key": "done"}}},
                {"id": "7", "to": {"name": "Cancelled as moot", "statusCategory": {"key": "done"}}},
                {"id": "8", "to": {"name": "Obsolete", "statusCategory": {"key": "done"}}}]}),
            ),
            _ => (200, t.clone()),
        };
    }
    if !key.starts_with("DEAD") {
        match sub {
            Some("transitions") => {
                assert_eq!(body["transition"]["id"], "5", "not Blocked");
                t["fields"]["status"] =
                    json!({"name": "In Progress", "statusCategory": {"key": "indeterminate"}});
            }
            Some("comment") => {
                let mut all = t["fields"]["comment"]["comments"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                all.push(
                    json!({"id": all.len().to_string(), "author": {"displayName": "Me"},
                    "created": now(), "body": body["body"]}),
                );
                t["fields"]["comment"] = json!({ "comments": all });
            }
            _ => {
                for (k, v) in body["fields"].as_object().unwrap() {
                    t["fields"][k] = v.clone();
                }
            }
        }
    }
    let lost = key.starts_with("LOST") || key.starts_with("DEAD");
    (if lost { 502 } else { 204 }, Value::Null)
}

fn raw(key: &str, status: &str, category: &str) -> Value {
    json!({"key": key, "fields": {
        "summary": "s", "status": {"name": status, "statusCategory": {"key": category}},
        "issuetype": {"name": "Task"}, "priority": {"name": "Low"}, "labels": [],
        "updated": "2026-12-20T00:00:00.000+0000"}})
}

/// PR 403 may not be labelled, and labelling 502 or 503 works without saying so.
fn github(method: &str, path: &str, body: &Value) -> (u16, Value) {
    let mut f = FAKE.lock().unwrap();
    if path == "/gh/graphql" {
        let q = body["query"].as_str().unwrap();
        if let Some((what, id)) = q.split_once("(input:{pullRequestId:\"") {
            let n = id.split('"').next().unwrap();
            f.writes.push(format!("{what} {n}"));
            if n == "403" {
                let why = json!([{"message": "not yours"}]);
                return (200, json!({"data": {"x": null}, "errors": why}));
            }
            f.drafts.insert(n.into(), what.ends_with("ToDraft"));
            return match n {
                "502" => (502, Value::Null),
                _ => (200, json!({"data": {"x": {}}})),
            };
        }
        let n: u64 = (q
            .split("number:")
            .nth(1)
            .unwrap()
            .split(')')
            .next()
            .unwrap())
        .parse()
        .unwrap();
        if q.ends_with("{id}}}") {
            let id = json!({"pullRequest": {"id": n.to_string()}});
            return (200, json!({"data": {"repository": id}}));
        }
        let draft = f.drafts.get(&n.to_string()).copied().unwrap_or(n == 77);
        let state = if n == 88 { "MERGED" } else { "OPEN" };
        let hidden = n == 503 && std::mem::take(&mut f.lagging);
        let labels: Vec<Value> = (f.labels.get(&n).into_iter().flatten())
            .filter(|_| !hidden)
            .map(|l| json!({"name": l}))
            .collect();
        let pr = json!({"number": n, "title": "x", "url": "u", "state": state, "isDraft": draft,
            "updatedAt": "2026-12-20T00:00:00Z", "mergeable": "MERGEABLE", "baseRefName": "main",
            "repository": {"name": "admin", "owner": {"login": "o"}, "defaultBranchRef": {"name": "main"}},
            "author": {"login": "me"}, "labels": {"nodes": labels}});
        return (200, json!({"data": {"p0": {"pullRequest": pr}}}));
    }
    f.writes.push(format!("{method} {path}"));
    let mut segs = path
        .trim_start_matches("/gh/repos/o/admin/issues/")
        .split('/');
    let n: u64 = segs.next().unwrap().parse().unwrap();
    if n == 403 {
        return (403, json!({"message": "not yours"}));
    }
    let of = f.labels.entry(n).or_default();
    if method == "POST" {
        of.push(body["labels"][0].as_str().unwrap().into());
    } else {
        of.retain(|l| Some(l.as_str()) != segs.clone().nth(1));
    }
    f.lagging |= n == 503;
    (if n > 500 { 502 } else { 200 }, json!([]))
}

/// A store with one item for a PR, as GitHub has it.
fn with_pr(n: u64) -> (Mutex<Store>, i64, String) {
    LazyLock::force(&FAKE);
    let mut s = Store::open_in_memory("web").unwrap();
    s.create_board(NewBoard {
        slug: "b".into(),
        name: None,
    })
    .unwrap();
    let url = format!("https://github.com/o/admin/pull/{n}");
    let new = NewItem {
        title: "x".into(),
        links: vec![url],
        ..Default::default()
    };
    let id = s.create_item("b", new).unwrap().id;
    let known = Github::new().unwrap().one(&PrId {
        owner: "o".into(),
        repo: "admin".into(),
        number: n,
    });
    let b = s.board("b").unwrap();
    let f = store::Fetched {
        referred: vec![Remote::Pr(known.unwrap())],
        ..Default::default()
    };
    s.apply(&b, f).unwrap();
    (Mutex::new(s), id, format!("pr:o/admin#{n}"))
}

fn run(s: &Mutex<Store>, op: Option<Op>) -> Op {
    run_queued(s).unwrap();
    s.lock().unwrap().op(op.unwrap().id).unwrap()
}

#[test]
fn a_pr_leaves_draft_on_github_and_goes_back() {
    let state = |s: &Mutex<Store>, key: &str| s.lock().unwrap().pr(key).unwrap().unwrap().state;
    let draft = |s: &Mutex<Store>, id, on| {
        let m = MarkRequest { prs: vec![], on };
        crate::server::draft(&mut s.lock().unwrap(), id, &m).map(|mut ops| ops.pop())
    };
    // The answer about 502 is lost.
    for n in [21, 502] {
        let (s, id, key) = with_pr(n);
        assert!(draft(&s, id, false).is_err(), "it isn't one");
        let op = draft(&s, id, true).unwrap();
        // It shows before GitHub has it.
        assert_eq!(
            s.lock().unwrap().row(id).unwrap().prs[0].pr.state,
            PrState::Draft
        );
        let op = run(&s, op);
        assert_eq!(
            (op.state, state(&s, &key)),
            (OpState::Done, PrState::Draft),
            "{:?}",
            op.error
        );
        let back = s.lock().unwrap().undo_op(op.id).unwrap();
        assert_eq!(run(&s, back).state, OpState::Done);
        assert_eq!(state(&s, &key), PrState::Open);
    }
    let (s, id, key) = with_pr(403);
    let op = draft(&s, id, true).unwrap();
    let op = run(&s, op);
    assert_eq!(
        (op.state, state(&s, &key)),
        (OpState::Failed, PrState::Open)
    );
    assert!(op.error.unwrap().contains("not yours"));
    // Merged since it was last read.
    let (s, id, key) = with_pr(88);
    let write = Write::Draft(false);
    let op = (s.lock().unwrap().enqueue_on_pr(id, &key, write)).unwrap();
    let op = run(&s, op);
    assert_eq!(op.state, OpState::Failed);
    assert!(op.error.unwrap().contains("isn't open any more"));
}

#[test]
fn a_label_goes_to_github_and_comes_off_again() {
    let on = |on| {
        Write::Label(Labelling {
            name: "ready-for-approval".into(),
            on,
        })
    };
    let setup = with_pr;
    let has = |s: &Mutex<Store>, key: &str| {
        let p = s.lock().unwrap().pr(key).unwrap().unwrap();
        p.label("ready-for-approval").is_some()
    };
    // GitHub took it and the answer was lost; 503 is also slow to show it.
    for n in [1, 502, 503] {
        let (s, id, key) = setup(n);
        let op = s.lock().unwrap().enqueue_on_pr(id, &key, on(true)).unwrap();
        let op = run(&s, op);
        assert_eq!(
            (op.state, has(&s, &key)),
            (OpState::Done, true),
            "{:?}",
            op.error
        );
        let back = s.lock().unwrap().undo_op(op.id).unwrap();
        assert_eq!(run(&s, back).state, OpState::Done);
        assert!(!has(&s, &key));
    }
    for (n, why) in [(403, "not yours"), (77, "isn't open")] {
        let (s, id, key) = setup(n);
        let op = s.lock().unwrap().enqueue_on_pr(id, &key, on(true)).unwrap();
        let op = run(&s, op);
        assert_eq!((op.state, has(&s, &key)), (OpState::Failed, false));
        assert!(op.error.unwrap().contains(why));
        assert!(s.lock().unwrap().row(id).unwrap().is(Is::Refused));
    }
    // Abandoned before it was sent: told, and not done again unasked.
    let (s, id, key) = setup(6);
    let op = s.lock().unwrap().enqueue_on_pr(id, &key, on(true)).unwrap();
    s.lock().unwrap().next_op().unwrap();
    assert_eq!(run(&s, op).state, OpState::Failed);
    assert!(!has(&s, &key) && !FAKE.lock().unwrap().labels.contains_key(&6));
    // Abandoned, asked for again before that is settled, and this time done.
    let (s, id, key) = setup(8);
    s.lock().unwrap().enqueue_on_pr(id, &key, on(true)).unwrap();
    s.lock().unwrap().next_op().unwrap();
    let again = s.lock().unwrap().enqueue_on_pr(id, &key, on(true)).unwrap();
    let again = run(&s, again);
    assert_eq!((again.state, has(&s, &key)), (OpState::Done, true));
    let back = s.lock().unwrap().undo_op(again.id).unwrap();
    assert_eq!((run(&s, back).state, has(&s, &key)), (OpState::Done, false));
    // Taken off on GitHub since it was last read: put on again, not taken for done.
    let (s, id, key) = setup(9);
    let op = s.lock().unwrap().enqueue_on_pr(id, &key, on(true)).unwrap();
    run(&s, op);
    FAKE.lock().unwrap().labels.remove(&9);
    let op = s.lock().unwrap().enqueue_on_pr(id, &key, on(true)).unwrap();
    assert_eq!(run(&s, op).state, OpState::Done);
    assert!(FAKE.lock().unwrap().labels.contains_key(&9));
    // Already there: not this op's to take off.
    let (s, id, key) = setup(5);
    let op = s.lock().unwrap().enqueue_on_pr(id, &key, on(true)).unwrap();
    FAKE.lock()
        .unwrap()
        .labels
        .insert(5, vec!["ready-for-approval".into()]);
    let op = run(&s, op);
    assert_eq!((op.state, op.from.clone()), (OpState::Done, None));
    assert!(s.lock().unwrap().undo_op(op.id).is_err());
}

/// A store with one item for `key`, which Jira has too.
fn setup(key: &str) -> (Mutex<Store>, i64) {
    FAKE.lock()
        .unwrap()
        .tickets
        .insert(key.into(), raw(key, "To Do", "new"));
    let mut s = Store::open_in_memory("web").unwrap();
    s.create_board(NewBoard {
        slug: "b".into(),
        name: None,
    })
    .unwrap();
    let src = json!({"jira": {"site": "j.example", "project": "NEW", "jql": "x"}});
    let b = s
        .set_sources("b", serde_json::from_value(src).unwrap())
        .unwrap();
    let t = Jira::new("j.example")
        .unwrap()
        .read(key)
        .map_err(String::from)
        .unwrap();
    s.apply(
        &b,
        store::Fetched {
            tickets: Some(vec![t]),
            ..Default::default()
        },
    )
    .unwrap();
    let id = s.find(None, key).unwrap()[0];
    (Mutex::new(s), id)
}

fn send(s: &Mutex<Store>, id: i64, w: Write) -> Op {
    let op = s.lock().unwrap().enqueue(id, w).unwrap().unwrap();
    run_queued(s).unwrap();
    s.lock().unwrap().op(op.id).unwrap()
}

fn writes(key: &str) -> usize {
    let f = FAKE.lock().unwrap();
    f.writes
        .iter()
        .filter(|w| w.contains(&format!("/{key}")))
        .count()
}

#[test]
fn fields_land_and_the_cache_follows() {
    let (s, id) = setup("OK-1");
    assert_eq!(
        send(&s, id, Write::Status(Phase::Progress)).state,
        OpState::Done
    );
    assert_eq!(
        send(&s, id, Write::Priority(Priority::High)).state,
        OpState::Done
    );
    let op = send(&s, id, Write::Title("New name".into()));
    assert_eq!(op.state, OpState::Done);
    let r = s.lock().unwrap().row(id).unwrap();
    assert_eq!(
        (r.phase, r.priority, r.title.as_str()),
        (Some(Phase::Progress), Some(Priority::High), "New name")
    );
    // Neither Duplicate nor Obsolete is what Done means, so it is refused, naming what there is.
    let op = send(&s, id, Write::Status(Phase::Done));
    assert!(op.error.unwrap().contains("In Progress"));
}

#[test]
fn someone_elses_change_is_not_overwritten() {
    let (s, id) = setup("RACE-1");
    FAKE.lock().unwrap().tickets.get_mut("RACE-1").unwrap()["fields"]["priority"] =
        json!({"name": "Highest"});
    let op = send(&s, id, Write::Priority(Priority::High));
    assert_eq!((op.state, writes("RACE-1")), (OpState::Failed, 0));
    // The failure showed the new value, so a retry starts from it.
    assert_eq!(
        s.lock().unwrap().row(id).unwrap().priority,
        Some(Priority::Highest)
    );
    s.lock().unwrap().retry_op(op.id).unwrap();
    run_queued(&s).unwrap();
    assert_eq!(s.lock().unwrap().op(op.id).unwrap().state, OpState::Done);
}

#[test]
fn a_lost_answer_is_checked_not_resent() {
    let (s, id) = setup("LOST-1");
    let op = send(
        &s,
        id,
        Write::Comment("**done** in `x`, see [notes](../x.md)\n\n3. third".into()),
    );
    assert_eq!((op.state, writes("LOST-1")), (OpState::Done, 1));

    // The same words again, never received: the first comment doesn't stand in for this one.
    let lost = FAKE.lock().unwrap().tickets.remove("LOST-1").unwrap();
    let mut t = lost.clone();
    t["key"] = json!("DEAD-1");
    FAKE.lock()
        .unwrap()
        .tickets
        .insert("DEAD-1".into(), t.clone());
    let before = Jira::new("j.example")
        .unwrap()
        .read("DEAD-1")
        .map_err(String::from)
        .unwrap();
    assert!(!landed(&op, None, Some(&before), &before));
    assert!(landed(&op, None, None, &before));
    // Nor do someone else's same words.
    let ana = Person {
        id: "a".into(),
        name: "Ana".into(),
    };
    assert!(!landed(&op, Some(&ana), None, &before));
}

#[test]
fn a_new_ticket_joins_its_item_and_its_doc() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("feature")).unwrap();
    let file = dir.path().join("feature/x.md");
    std::fs::write(&file, "# X\n\nWhy.\n").unwrap();
    let rules = docs::tests::EXAMPLE;
    std::fs::write(dir.path().join("tracks.toml"), rules).unwrap();
    let root = dir.path().to_str().unwrap();
    LazyLock::force(&FAKE);
    let mut s = Store::open_in_memory("web").unwrap();
    s.create_board(NewBoard {
        slug: "b".into(),
        name: None,
    })
    .unwrap();
    let src = json!({"docs": {"root": root}, "jira": {"site": "j.example", "project": "NEW", "jql": "x"}});
    let b = s
        .set_sources("b", serde_json::from_value(src).unwrap())
        .unwrap();
    let read = docs::read(root).unwrap();
    s.apply(
        &b,
        store::Fetched {
            docs: Some((root.into(), read)),
            ..Default::default()
        },
    )
    .unwrap();
    let id = s.find(None, "x").unwrap()[0];
    crate::server::new_ticket(&mut s, id, None).unwrap();
    let s = Mutex::new(s);
    run_queued(&s).unwrap();
    let key = s.lock().unwrap().item(id).unwrap().ticket.unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(text, format!("---\njira: {key}\n---\n\n# X\n\nWhy.\n"));
}

#[test]
fn a_create_that_got_through_is_found_not_repeated() {
    let (s, _) = setup("OK-2");
    let id = {
        let mut s = s.lock().unwrap();
        s.create_board(NewBoard {
            slug: "l".into(),
            name: None,
        })
        .unwrap();
        let src = json!({"jira": {"site": "j.example", "project": "NEW"}});
        s.set_sources("l", serde_json::from_value(src).unwrap())
            .unwrap();
        let new = NewItem {
            title: "lost one".into(),
            ..Default::default()
        };
        let id = s.create_item("l", new).unwrap().id;
        crate::server::new_ticket(&mut s, id, None).unwrap();
        id
    };
    run_queued(&s).unwrap();
    let made = || {
        let f = FAKE.lock().unwrap();
        f.tickets
            .values()
            .filter(|t| t["fields"]["summary"] == "lost one")
            .count()
    };
    let mut s = s.into_inner().unwrap();
    assert_eq!((s.item(id).unwrap().links.len(), made()), (1, 1));
    assert!(crate::server::new_ticket(&mut s, id, None).is_err());
}

#[test]
fn an_undo_leaves_later_changes_alone() {
    let (s, id) = setup("UNDO-1");
    let op = send(&s, id, Write::Priority(Priority::High));
    let set = |p: &str| {
        FAKE.lock().unwrap().tickets.get_mut("UNDO-1").unwrap()["fields"]["priority"] =
            json!({"name": p});
    };
    set("Highest");
    let back = s.lock().unwrap().undo_op(op.id).unwrap().unwrap();
    run_queued(&s).unwrap();
    assert_eq!(
        s.lock().unwrap().op(back.id).unwrap().state,
        OpState::Failed
    );
    s.lock().unwrap().drop_op(back.id).unwrap();

    // Someone else had already made this change, so there is nothing of ours to undo.
    set("Lowest");
    let op = send(&s, id, Write::Priority(Priority::Lowest));
    assert_eq!((op.state, op.from), (OpState::Done, None));
    assert!(s.lock().unwrap().undo_op(op.id).is_err());
}

#[test]
fn a_replaced_description_is_not_undone_from_markdown() {
    let (s, id) = setup("DESC-1");
    let op = send(&s, id, Write::Description("new".into()));
    assert_eq!(op.state, OpState::Done);
    assert!(s.lock().unwrap().undo_op(op.id).is_err());
}

#[test]
fn a_dead_senders_writes_are_settled_by_what_jira_has() {
    let (s, id) = setup("OK-3");
    let mut st = s.into_inner().unwrap();
    st.enqueue(id, Write::Priority(Priority::High)).unwrap();
    // Taken, and sent, by a process that died before saying so.
    let got = st.next_op().unwrap().unwrap();
    Jira::new("j.example")
        .unwrap()
        .write("OK-3", &got.write)
        .map_err(String::from)
        .unwrap();
    // Taken but never sent.
    let (s2, id2) = setup("OK-4");
    let mut st2 = s2.into_inner().unwrap();
    st2.enqueue(id2, Write::Priority(Priority::High)).unwrap();
    let not = st2.next_op().unwrap().unwrap();
    for (st, op, want) in [(st, got, OpState::Done), (st2, not, OpState::Failed)] {
        let s = Mutex::new(st);
        run_queued(&s).unwrap();
        assert_eq!(s.lock().unwrap().op(op.id).unwrap().state, want);
    }
    assert_eq!((writes("OK-3"), writes("OK-4")), (1, 0));
}

#[test]
fn a_ticket_with_the_same_title_is_not_taken_for_ours() {
    LazyLock::force(&FAKE);
    let mut twin = raw("NEW-77", "To Do", "new");
    twin["fields"]["summary"] = json!("same words");
    twin["fields"]["created"] = json!("2026-12-20T00:00:00.000+0000");
    FAKE.lock().unwrap().tickets.insert("NEW-77".into(), twin);
    let api = Jira::new("j.example").unwrap();
    assert!(api.created_by("some marker").unwrap().is_none());
}

#[test]
fn one_process_sends_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("brd.db");
    let (a, b) = (
        Store::open(&path, "web").unwrap(),
        Store::open(&path, "cli").unwrap(),
    );
    let held = a.sender_lock().unwrap().unwrap();
    held.lock().unwrap();
    let other = b.sender_lock().unwrap().unwrap();
    assert!(other.try_lock().is_err());
    drop(held);
    // Not at once: a process that another test is starting holds it too, until it runs.
    other.lock().unwrap();
}
