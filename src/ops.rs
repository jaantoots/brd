//! Carrying out writes. An op is attempted once: before writing, the ticket is read, and if an
//! answer is lost it is read again rather than written twice.

use std::sync::Mutex;
use std::time::Duration;

use crate::sources::docs;
use crate::sources::jira::{Failed, Jira};
use crate::store::{self, OpDone, Store};
use brd_model::derive::hash;
use brd_model::*;

/// How long a sender may take before its op counts as lost.
pub const LOST_SECS: i64 = 120;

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

/// Settle ops whose process died mid-send: see what the ticket says.
pub fn settle_lost(store: &Mutex<Store>) -> store::Result<()> {
    let lost = store.lock().expect("store lock").lost_ops(LOST_SECS)?;
    for op in lost {
        let why = "brd stopped before Jira confirmed this".to_string();
        let result = (|| {
            let (api, item, _) = context(store, &op)?;
            let key = item.ticket.ok_or(why.clone())?;
            let t = api.read(&key)?;
            landed(&op, &t).then_some(OpDone::Wrote(t)).ok_or(why)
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
        return create(store, &api, &item, &board, new);
    }
    let key = item.ticket.ok_or("the item has no ticket")?;
    let before = api.read(&key)?;
    if let Some(now) = op.write.current(&before) {
        if same(&now, &op.write) {
            return Ok(OpDone::Wrote(before));
        }
        if op.from.as_ref().is_some_and(|from| !same(from, &now)) {
            let held = match &now {
                Write::Description(_) => "edited".to_string(),
                w => format!("changed to {}", w.text()),
            };
            let _ = store.lock().expect("store lock").learn(before);
            return Err(format!("{key} was {held} in Jira meanwhile"));
        }
    }
    match api.write(&key, &op.write) {
        Ok(()) => {}
        Err(Failed::Refused(e)) => return Err(e),
        Err(Failed::Lost(e)) => {
            for pause in [1, 4, 10] {
                std::thread::sleep(Duration::from_secs(pause));
                if let Ok(t) = api.read(&key)
                    && landed(op, &t)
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
        t
    })))
}

fn create(
    store: &Mutex<Store>,
    api: &Jira,
    item: &Item,
    board: &Board,
    new: &NewTicket,
) -> Result<OpDone, String> {
    let src = board.sources.jira.as_ref().expect("checked in context");
    let project = src
        .project
        .as_ref()
        .ok_or("the board's Jira source names no project")?;
    let me = store
        .lock()
        .expect("store lock")
        .me()
        .map_err(|e| e.to_string())?;
    let key = match api.create(new, project, &src.labels, me.jira.as_ref()) {
        Ok(k) => k,
        Err(Failed::Refused(e)) => return Err(e),
        Err(Failed::Lost(e)) => {
            return Err(format!("{e}. Look in Jira before retrying: it may exist"));
        }
    };
    // From here the ticket exists, so nothing may fail the op: a retry would make a second one.
    if let (Some(name), Some(d)) = (&item.doc, &board.sources.docs) {
        let doc = docs::read(&d.root)
            .ok()
            .and_then(|all| all.into_iter().find(|x| x.name == *name));
        let wrote = doc.map(|doc| docs::set_front(&d.root, &doc.path, "jira", &key));
        if !matches!(wrote, Some(Ok(()))) {
            eprintln!("brd: {key} was created, but its key is not in {name}'s frontmatter");
        }
    }
    Ok(OpDone::Created(api.read(&key).unwrap_or_else(|_| Ticket {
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

fn same(a: &Write, b: &Write) -> bool {
    match (a, b) {
        (Write::Assignee(a), Write::Assignee(b)) => {
            a.as_ref().map(|p| &p.id) == b.as_ref().map(|p| &p.id)
        }
        (Write::Description(a), Write::Description(b)) => hash(a) == hash(b),
        _ => a == b,
    }
}

/// Whether the ticket shows that the op got through.
fn landed(op: &Op, t: &Ticket) -> bool {
    match &op.write {
        Write::Comment(text) => {
            let sent = hash(text);
            // Jira's clock and ours may differ a little.
            let since = chrono::DateTime::parse_from_rfc3339(&op.at)
                .map(|d| (d - chrono::Duration::minutes(2)).to_utc())
                .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
                .unwrap_or_default();
            (t.comments.iter()).any(|c| c.at >= since && hash(&c.body) == sent)
        }
        w => w.current(t).is_some_and(|now| same(&now, w)),
    }
}

#[cfg(test)]
#[path = "ops_tests.rs"]
mod tests;
