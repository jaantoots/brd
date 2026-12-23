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
}

static FAKE: LazyLock<Mutex<Fake>> = LazyLock::new(|| {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    // SAFETY: only these tests read or write these variables, after this initialises.
    unsafe {
        std::env::set_var(
            "BRD_JIRA_URL",
            format!("http://{}", l.local_addr().unwrap()),
        );
        std::env::set_var("JIRA_LOGIN", "u");
        std::env::set_var("JIRA_API_TOKEN", "t");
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
            let (status, out) = answer(method, path, &body);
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
    if path == "/issue" {
        let mut t = raw("NEW-1", "To Do", "new");
        t["fields"]["summary"] = body["fields"]["summary"].clone();
        f.tickets.insert("NEW-1".into(), t);
        return (201, json!({"key": "NEW-1"}));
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
                {"id": "5", "to": {"name": "In Progress", "statusCategory": {"key": "indeterminate"}}}]}),
            ),
            _ => (200, t.clone()),
        };
    }
    if !key.starts_with("DEAD") {
        match sub {
            Some("transitions") => {
                t["fields"]["status"] =
                    json!({"name": "In Progress", "statusCategory": {"key": "indeterminate"}});
            }
            Some("comment") => {
                let at = chrono::Utc::now()
                    .format("%Y-%m-%dT%H:%M:%S%.3f+0000")
                    .to_string();
                t["fields"]["comment"] = json!({"comments": [
                    {"id": "1", "author": {"displayName": "Me"}, "created": at, "body": body["body"]}]});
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
    let r = s.lock().unwrap().row(id).unwrap();
    assert_eq!(
        (r.phase, r.priority),
        (Some(Phase::Progress), Some(Priority::High))
    );
    // A status the workflow doesn't offer from here is refused, naming what it does.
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
    let op = send(&s, id, Write::Comment("**done** in `x`".into()));
    assert_eq!((op.state, writes("LOST-1")), (OpState::Done, 1));
}

#[test]
fn a_new_ticket_joins_its_item_and_its_doc() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("feature")).unwrap();
    let file = dir.path().join("feature/x.md");
    std::fs::write(&file, "# X\n\nWhy.\n").unwrap();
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
    assert_eq!(
        s.lock().unwrap().item(id).unwrap().ticket.as_deref(),
        Some("NEW-1")
    );
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "---\njira: NEW-1\n---\n\n# X\n\nWhy.\n"
    );
}
