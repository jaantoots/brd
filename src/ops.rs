//! Carrying out writes. An op is attempted once: before writing, the ticket is read, and if an
//! answer is lost it is read again rather than written twice.

use std::sync::Mutex;
use std::time::Duration;

use crate::adf;
use crate::sources::docs;
use crate::sources::jira::{Failed, Jira};
use crate::store::{self, OpDone, Store};
use brd_model::derive::hash;
use brd_model::*;

/// How long a sender may take before its op counts as lost.
pub const LOST_SECS: i64 = 300;

/// Send everything queued. Safe to call from several processes at once.
pub fn run_queued(store: &Mutex<Store>) -> store::Result<usize> {
    let mut n = 0;
    loop {
        let op = store.lock().expect("store lock").next_op()?;
        let Some(op) = op else { return Ok(n) };
        let result = attempt(store, &op);
        store.lock().expect("store lock").finish_op(&op, result)?;
        n += 1;
    }
}

/// Settle ops whose process died mid-send: see what Jira says.
pub fn settle_lost(store: &Mutex<Store>) -> store::Result<()> {
    let lost = store.lock().expect("store lock").lost_ops(LOST_SECS)?;
    for op in lost {
        let why = "brd stopped before Jira confirmed this".to_string();
        let result = (|| {
            let (api, item, board) = context(store, &op)?;
            if let Write::Create(new) = &op.write {
                let t = api.created_since(project(&board)?, &new.title, &op.at)?;
                return t.map(|t| adopt(&item, &board, t)).ok_or(why);
            }
            let t = api.read(op.target.as_deref().ok_or(why.clone())?)?;
            landed(&op, None, &t).then_some(OpDone::Wrote(t)).ok_or(why)
        })();
        store.lock().expect("store lock").finish_op(&op, result)?;
    }
    Ok(())
}

fn context(store: &Mutex<Store>, op: &Op) -> Result<(Jira, Item, Board), String> {
    let s = store.lock().expect("store lock");
    let item = s.item(op.item_id).map_err(|e| e.to_string())?;
    let board = s.board_of(&item).map_err(|e| e.to_string())?;
    drop(s);
    let site = &board
        .sources
        .jira
        .as_ref()
        .ok_or("the board has no Jira source")?
        .site;
    Ok((Jira::new(site)?, item, board))
}

fn attempt(store: &Mutex<Store>, op: &Op) -> Result<OpDone, String> {
    let (api, item, board) = context(store, op)?;
    if let Write::Create(new) = &op.write {
        return create(store, &api, op, &item, &board, new);
    }
    let key = op.target.clone().ok_or("the write names no ticket")?;
    let before = api.read(&key)?;
    // An earlier attempt may have got through after all.
    if op.tries > 1 && matches!(op.write, Write::Comment(_)) && landed(op, None, &before) {
        return Ok(OpDone::Wrote(before));
    }
    if !matches!(op.write, Write::Comment(_)) {
        let now = op.write.current(&before);
        if now.as_ref().is_some_and(|n| same(n, &op.write)) {
            return Ok(OpDone::Already(before));
        }
        let held = match (&op.from, &now) {
            (Some(a), Some(b)) => same(a, b),
            (None, None) => true,
            _ => false,
        };
        if !held {
            let how = match &now {
                Some(Write::Description(_)) => "edited".to_string(),
                Some(w) => format!("changed to {}", w.text()),
                None => "changed to something brd doesn't know".into(),
            };
            let _ = store.lock().expect("store lock").learn(before);
            return Err(format!("{key} was {how} in Jira meanwhile"));
        }
    }
    match api.write(&key, &op.write) {
        Ok(()) => {}
        Err(Failed::Refused(e)) => return Err(e),
        Err(Failed::Lost(e)) => {
            for pause in [1, 4, 10] {
                std::thread::sleep(Duration::from_secs(pause));
                if let Ok(t) = api.read(&key)
                    && landed(op, Some(&before), &t)
                {
                    return Ok(OpDone::Wrote(t));
                }
            }
            return Err(e);
        }
    }
    // It landed; if reading it back fails, show what was written.
    Ok(OpDone::Wrote(api.read(&key).unwrap_or_else(|_| {
        let mut t = before;
        op.write.apply(&mut t);
        t.updated_at = store::now();
        t
    })))
}

fn project(board: &Board) -> Result<&str, String> {
    (board
        .sources
        .jira
        .as_ref()
        .and_then(|j| j.project.as_deref()))
    .ok_or_else(|| "the board's Jira source names no project".into())
}

fn create(
    store: &Mutex<Store>,
    api: &Jira,
    op: &Op,
    item: &Item,
    board: &Board,
    new: &NewTicket,
) -> Result<OpDone, String> {
    let project = project(board)?;
    let made = |t| adopt(item, board, t);
    // An earlier attempt may have got through after all.
    if op.tries > 1
        && let Some(t) = api.created_since(project, &new.title, &op.at)?
    {
        return Ok(made(t));
    }
    let src = board.sources.jira.as_ref().expect("it names a project");
    let me = store
        .lock()
        .expect("store lock")
        .me()
        .map_err(|e| e.to_string())?;
    let key = match api.create(new, project, &src.labels, me.jira.as_ref()) {
        Ok(k) => k,
        Err(Failed::Refused(e)) => return Err(e),
        Err(Failed::Lost(e)) => {
            for pause in [2, 6, 12] {
                std::thread::sleep(Duration::from_secs(pause));
                if let Ok(Some(t)) = api.created_since(project, &new.title, &op.at) {
                    return Ok(made(t));
                }
            }
            return Err(e);
        }
    };
    // From here the ticket exists, so nothing may fail the op.
    Ok(made(api.read(&key).unwrap_or_else(|_| Ticket {
        url: format!("https://{}/browse/{key}", src.site),
        title: new.title.clone(),
        phase: Phase::Todo,
        status: Phase::Todo.name().into(),
        issue_type: new.issue_type.to_lowercase(),
        priority: new.priority,
        assignee: me.jira.clone(),
        parent: None,
        labels: src.labels.clone(),
        description: new.description.clone(),
        comments: vec![],
        updated_at: store::now(),
        key,
    })))
}

/// Write a new ticket's key into the doc it came from.
fn adopt(item: &Item, board: &Board, t: Ticket) -> OpDone {
    if let (Some(name), Some(d)) = (&item.doc, &board.sources.docs) {
        let doc = docs::read(&d.root)
            .ok()
            .and_then(|all| all.into_iter().find(|x| x.name == *name));
        let wrote = doc.map(|doc| docs::set_front(&d.root, &doc.path, "jira", &t.key));
        if !matches!(wrote, Some(Ok(()))) {
            eprintln!(
                "brd: {} was created; add `jira: {0}` to {name}'s frontmatter",
                t.key
            );
        }
    }
    OpDone::Created(t)
}

/// A text as it compares after a round trip through Jira's format.
fn settled(text: &str) -> String {
    hash(&adf::to_markdown(&adf::from_markdown(text)))
}

fn same(a: &Write, b: &Write) -> bool {
    match (a, b) {
        (Write::Assignee(a), Write::Assignee(b)) => {
            a.as_ref().map(|p| &p.id) == b.as_ref().map(|p| &p.id)
        }
        (Write::Description(a), Write::Description(b)) => settled(a) == settled(b),
        _ => a == b,
    }
}

/// Whether the ticket shows that the op got through. A comment counts only if it wasn't there
/// `before`, or, not knowing that, if it is newer than the op.
fn landed(op: &Op, before: Option<&Ticket>, t: &Ticket) -> bool {
    let Write::Comment(text) = &op.write else {
        return op.write.current(t).is_some_and(|now| same(&now, &op.write));
    };
    let sent = settled(text);
    let since = chrono::DateTime::parse_from_rfc3339(&op.at)
        .map(|d| (d - chrono::Duration::seconds(5)).to_utc())
        .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
        .unwrap_or_default();
    t.comments.iter().any(|c| {
        let new = match before {
            Some(b) => !b.comments.iter().any(|x| x.id == c.id),
            None => c.at >= since,
        };
        new && settled(&c.body) == sent
    })
}

#[cfg(test)]
#[path = "ops_tests.rs"]
mod tests;
