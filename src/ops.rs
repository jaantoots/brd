//! Carrying out writes, to Jira but for those on a PR, which go to GitHub. An op is attempted once: before writing, the ticket is read, and if an
//! answer is lost it is read again rather than written twice.

use std::sync::Mutex;
use std::time::Duration;

use crate::adf;
use crate::sources::docs;
use crate::sources::github::Github;
use crate::sources::jira::{Failed, Jira};
use crate::store::{self, OpDone, Store};
use brd_model::derive::hash;
use brd_model::*;

/// Settle what an earlier sender left open, then send everything queued.
///
/// One process sends at a time, holding a file lock that goes with it if it dies. So an op found
/// `sending` here was abandoned, however long ago, and nobody else will finish it.
pub fn run_queued(store: &Mutex<Store>) -> store::Result<usize> {
    let lock = {
        let s = store.lock().expect("store lock");
        if !s.has_ops()? {
            return Ok(0);
        }
        s.sender_lock()?
    };
    if let Some(f) = &lock {
        f.lock()
            .map_err(|e| store::Error::BadRequest(format!("cannot lock for sending: {e}")))?;
    }
    let abandoned = store.lock().expect("store lock").sending_ops()?;
    for op in abandoned {
        let result = settle(store, &op);
        store.lock().expect("store lock").finish_op(&op, result)?;
    }
    let mut n = 0;
    loop {
        let op = store.lock().expect("store lock").next_op()?;
        let Some(op) = op else { return Ok(n) };
        let result = attempt(store, &op);
        store.lock().expect("store lock").finish_op(&op, result)?;
        n += 1;
    }
}

/// What Jira says became of a write whose sender died.
fn settle(store: &Mutex<Store>, op: &Op) -> Result<OpDone, String> {
    let why = "brd stopped before this was confirmed";
    if op.write.reverse().is_some() {
        // Not done again: it may have landed, and been taken back since. Nor ours to undo: who
        // did it can't be told.
        let p = Github::new()?.one(&target(store, op)?)?;
        return (op.write.shown_by(&p))
            .then_some(OpDone::OnPr(p, false))
            .ok_or(why.into());
    }
    let (api, item, board) = context(store, op)?;
    if matches!(op.write, Write::Create(_)) {
        let t = api.created_by(&marker(op))?;
        return t.map(|t| adopt(&item, &board, t)).ok_or(why.into());
    }
    let t = api.read(op.target.as_deref().ok_or(why)?)?;
    if landed(op, me(store).as_ref(), None, &t) {
        Ok(OpDone::Wrote(t))
    } else {
        Err(why.into())
    }
}

fn me(store: &Mutex<Store>) -> Option<Person> {
    store.lock().expect("store lock").me().ok()?.jira
}

/// Put on a ticket as it is created, so that it can be recognised.
fn marker(op: &Op) -> String {
    format!("{} {}", op.at, op.id)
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

/// The PR a write goes to.
fn target(store: &Mutex<Store>, op: &Op) -> Result<PrId, String> {
    let known = (op.target.as_deref())
        .and_then(|k| store.lock().expect("store lock").pr(k).ok()?)
        .ok_or("the PR isn't known here any more")?;
    Ok(known.id())
}

/// What is written on a PR is either so or not, so an answer that was lost is settled by looking.
fn on_pr(store: &Mutex<Store>, op: &Op) -> Result<OpDone, String> {
    let id = target(store, op)?;
    let api = Github::new()?;
    let done = |p: &Pr| op.write.shown_by(p);
    let before = api.one(&id)?;
    if done(&before) {
        return Ok(OpDone::OnPr(before, false));
    }
    let sent = match &op.write {
        Write::Label(l) if l.on && before.state != PrState::Open => {
            return Err(format!("{} isn't open for review", id.short()));
        }
        Write::Label(l) => api.label(&id, l),
        Write::Draft(_) if !before.state.live() => {
            return Err(format!("{} isn't open any more", id.short()));
        }
        Write::Draft(on) => api.draft(&id, *on),
        w => return Err(format!("a {} isn't written on a PR", w.field())),
    };
    let mut now = api.one(&id);
    if matches!(sent, Err(Failed::Lost(_))) {
        for pause in [1, 4, 10] {
            if now.as_ref().is_ok_and(done) {
                break;
            }
            std::thread::sleep(Duration::from_secs(pause));
            now = api.one(&id);
        }
    }
    match now {
        Ok(p) if done(&p) => Ok(OpDone::OnPr(p, true)),
        Ok(p) => {
            sent?;
            // GitHub took it and doesn't show it yet.
            let mut p = p;
            op.write.apply_to_pr(&mut p, op);
            // Newer than any read from before it.
            p.updated_at = p.updated_at.max(op.at.clone());
            Ok(OpDone::OnPr(p, true))
        }
        Err(e) => {
            sent?;
            let mut p = before;
            op.write.apply_to_pr(&mut p, op);
            // Newer than any read from before it.
            p.updated_at = p.updated_at.max(op.at.clone());
            eprintln!("brd: {} was changed, but not read again: {e}", id.short());
            Ok(OpDone::OnPr(p, true))
        }
    }
}

fn attempt(store: &Mutex<Store>, op: &Op) -> Result<OpDone, String> {
    if op.write.reverse().is_some() {
        return on_pr(store, op);
    }
    let (api, item, board) = context(store, op)?;
    if let Write::Create(new) = &op.write {
        return create(store, &api, op, &item, &board, new);
    }
    let key = op.target.clone().ok_or("the write names no ticket")?;
    let before = api.read(&key)?;
    // An earlier attempt may have got through after all.
    if op.tries > 1
        && matches!(op.write, Write::Comment(_))
        && landed(op, me(store).as_ref(), None, &before)
    {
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
                    && landed(op, me(store).as_ref(), Some(&before), &t)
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
        && let Some(t) = api.created_by(&marker(op))?
    {
        return Ok(made(t));
    }
    let src = board.sources.jira.as_ref().expect("it names a project");
    let me = store
        .lock()
        .expect("store lock")
        .me()
        .map_err(|e| e.to_string())?;
    let key = match api.create(new, project, &src.labels, me.jira.as_ref(), &marker(op)) {
        Ok(k) => k,
        Err(Failed::Refused(e)) => return Err(e),
        Err(Failed::Lost(e)) => {
            for pause in [2, 6, 12] {
                std::thread::sleep(Duration::from_secs(pause));
                if let Ok(Some(t)) = api.created_by(&marker(op)) {
                    return Ok(made(t));
                }
            }
            return Err(format!(
                "{e}. Jira may have it all the same; a retry looks first"
            ));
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
        let wrote = docs::read(&d.root).ok().and_then(|all| {
            let doc = all.docs.iter().find(|x| x.name == *name)?;
            let field = &all.rules.docs.ticket;
            Some(docs::set_front(&d.root, &doc.path, field, &t.key, false))
        });
        if !matches!(wrote, Some(Ok(()))) {
            eprintln!(
                "brd: {} was created; add {0} to {name}'s frontmatter",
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
fn landed(op: &Op, me: Option<&Person>, before: Option<&Ticket>, t: &Ticket) -> bool {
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
        new && settled(&c.body) == sent && me.is_none_or(|m| m.name == c.author)
    })
}

#[cfg(test)]
#[path = "ops_tests.rs"]
mod tests;
