//! What the session on an item is told: what you did about it in brd, and what changed on GitHub.

use std::collections::HashMap;
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::store::{Event, Store, is_you};
use brd_model::*;

/// Codex gives its commands the thread they run in; a session with this prefix is one.
pub const CODEX: &str = "codex:";
/// How long to leave a Codex session that couldn't be reached.
const AGAIN: Duration = Duration::from_secs(300);

/// An event as its session reads it. It says whose doing it is, as yours is a request.
pub fn line(e: &Event) -> String {
    let who = match e.actor.as_str() {
        a if is_you(a) => "you",
        "github" => "on GitHub,",
        "reviewer" => "the reviewer",
        a => a,
    };
    format!("{}: {who} {}", e.item, e.text)
}

/// Events as a message that arrives as if you had typed it: what you did in your words, then the rest as
/// brd's.
pub fn message(all: &[&Event]) -> String {
    let (yours, rest): (Vec<&Event>, Vec<_>) = all.iter().partition(|e| is_you(&e.actor));
    let yours = yours.iter().map(|e| match e.text.strip_prefix("said: ") {
        Some(said) => format!("{}: {said}", e.item),
        None => format!("{}: I {}", e.item, e.text),
    });
    let from = (!rest.is_empty()).then(|| "From brd:".into());
    let lines: Vec<String> = yours
        .chain(from)
        .chain(rest.iter().map(|e| line(e)))
        .collect();
    lines.join("\n")
}

/// What changed on GitHub that the session on an item has to know of. Not what happens to a draft, which it
/// is working on, and one line for all of it, as each line it is sent costs a turn.
pub fn news(before: &Row, after: &Row) -> Option<String> {
    let mut out = vec![];
    let mut merged = false;
    for p in after.prs.iter().map(|p| &p.pr) {
        let Some(was) = (before.prs.iter().map(|p| &p.pr)).find(|x| x.id() == p.id()) else {
            continue;
        };
        let name = p.id().short();
        match p.state {
            PrState::Merged if was.state != p.state => {
                merged = true;
                out.push(format!("{name} was merged"));
            }
            PrState::Closed if was.state != p.state => {
                out.push(format!("{name} was closed without merging"));
            }
            PrState::Open => {
                if p.review != was.review {
                    match p.review {
                        Review::Approved => out.push(format!("{name} was approved")),
                        Review::Changes => out.push(format!("{name} had changes requested")),
                        _ => {}
                    }
                }
                if p.threads > was.threads {
                    let s = if p.threads == 1 { "" } else { "s" };
                    out.push(format!("{name} has {} open thread{s}", p.threads));
                }
                if p.ci == Ci::Fail && was.ci != Ci::Fail {
                    out.push(format!("{name} fails CI"));
                }
                if p.conflict && !was.conflict {
                    out.push(format!("{name} has a conflict"));
                }
            }
            _ => {}
        }
    }
    if merged && !after.prs.iter().any(|p| p.pr.state.live()) {
        out.push("no PR is left open".into());
    }
    (!out.is_empty()).then(|| out.join("; "))
}

/// Queue what Codex sessions haven't been told as messages to them. One that is closed gets them when it is
/// resumed.
pub fn tell_codex(
    store: &Mutex<Store>,
    failed: &mut HashMap<String, Instant>,
) -> crate::store::Result<()> {
    let waiting = store.lock().expect("store lock").untold(None)?;
    let mut by: HashMap<String, Vec<Event>> = HashMap::new();
    for (session, e) in waiting {
        if session.starts_with(CODEX) {
            by.entry(session).or_default().push(e);
        }
    }
    failed.retain(|_, at| at.elapsed() < AGAIN);
    for (session, all) in by {
        if failed.contains_key(&session) {
            continue;
        }
        let sent = Command::new("codex")
            .args(["queue", "--thread", &session[CODEX.len()..], "--message"])
            .arg(message(&all.iter().collect::<Vec<_>>()))
            .output();
        let why = match sent {
            Ok(o) if o.status.success() => {
                let ids: Vec<i64> = all.iter().map(|e| e.id).collect();
                store.lock().expect("store lock").told(&ids, &session)?;
                continue;
            }
            Ok(o) => String::from_utf8_lossy(&o.stderr).trim().to_string(),
            Err(e) => e.to_string(),
        };
        eprintln!("brd: codex {}: {why}", &session[CODEX.len()..]);
        failed.insert(session, Instant::now());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_has_what_you_did_in_your_words() {
        let event = |actor: &str, text: &str| Event {
            id: 1,
            item: "PA-1".into(),
            actor: actor.into(),
            text: text.into(),
        };
        let news = event("github", "r#1 was approved");
        let said = event("web", "said: look at the logs");
        let did = event("cli", "marked r#1 ready for approval");
        assert_eq!(
            message(&[&said, &did]),
            "PA-1: look at the logs\nPA-1: I marked r#1 ready for approval"
        );
        assert_eq!(
            message(&[&news, &said]),
            "PA-1: look at the logs\nFrom brd:\nPA-1: on GitHub, r#1 was approved"
        );
    }
}
