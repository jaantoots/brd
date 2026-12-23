//! What a row says of itself: its facts, in words and by key.

use brd_model::*;

use crate::keys::Act;

pub fn open_ask(r: &Row) -> Option<&Ask> {
    r.asks.iter().find(|a| a.answer.is_none())
}

pub fn failed(r: &Row) -> impl Iterator<Item = &Op> {
    r.ops.iter().filter(|o| o.state == OpState::Failed)
}

pub fn sending(r: &Row) -> impl Iterator<Item = &Op> {
    (r.ops.iter()).filter(|o| matches!(o.state, OpState::Queued | OpState::Sending))
}

/// Fields brd can bring in line, the description apart.
pub fn fields(r: &Row) -> impl Iterator<Item = &Drift> {
    r.drift
        .iter()
        .filter(|d| d.fix.is_some() && d.field != "description")
}

/// What the digits would answer, as you see it: when this changes, look again.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Target {
    item: Option<i64>,
    ask: Option<i64>,
}

pub fn target(r: Option<&Row>) -> Target {
    Target {
        item: r.map(|r| r.id),
        ask: r.and_then(open_ask).map(|a| a.id),
    }
}

/// The question a reply is to, while it still wants one; else why not.
pub fn to_answer(r: Option<&Row>, ask: i64) -> Result<&Ask, String> {
    let a = r.and_then(|r| r.asks.iter().find(|a| a.id == ask));
    match a.map(|a| (a, &a.answer)) {
        None => Err("the question is gone; not sent".into()),
        Some((_, Some(said))) => Err(format!("already answered “{said}”; not sent")),
        Some((a, None)) => Ok(a),
    }
}

pub fn first_name(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or(name)
}

/// What a write asks for: `status To do → In progress`.
pub fn asked(o: &Op) -> String {
    match (&o.write, &o.from) {
        (Write::Label(l), _) => {
            let pr = o.target.as_deref().unwrap_or_default();
            let pr = pr.rsplit('/').next().unwrap_or_default();
            let what = if l.on { "on" } else { "off" };
            format!("{} {what} {pr}", l.name)
        }
        (Write::Comment(_) | Write::Description(_), _) => o.write.field().into(),
        (w, Some(from)) => format!("{} {} → {}", w.field(), from.text(), w.text()),
        (w, None) => format!("{} {}", w.field(), w.text()),
    }
}

/// Where a write that failed was going.
pub fn refuser(r: &Row) -> &'static str {
    match failed(r).next().map(|o| &o.write) {
        Some(Write::Label(_)) => "GitHub",
        _ => "Jira",
    }
}

/// PRs that can be said to be ready for approval, and those said to be.
pub fn markable(r: &Row) -> (Vec<&RowPr>, Vec<&RowPr>) {
    (r.prs.iter())
        .filter(|p| p.mark.is_some() && !p.is.contains(&Is::Approved))
        .partition(|p| !p.is.contains(&Is::Ready))
}

/// The key that shows more of a fact, or settles it.
pub fn key(r: &Row, is: Is) -> Option<Act> {
    Some(match is {
        Is::Question => Act::Reply,
        Is::Refused => Act::Retry,
        Is::Recurred => Act::GoSentry,
        Is::Ruling | Is::DocLeft => Act::GoDoc,
        Is::Due | Is::Waiting => Act::Hold,
        Is::Differs if r.key.is_none() => Act::Ticket,
        Is::Differs if r.drift.iter().any(|d| d.fix.is_some()) => Act::Diff,
        _ => return None,
    })
}

pub fn words(r: &Row, f: &Fact) -> String {
    let on = f.target.as_deref().unwrap_or_default();
    let more = match f.count {
        0 | 1 => String::new(),
        c => format!(" and {} more", c - 1),
    };
    match f.is {
        Is::Question => format!("{on} asks: {}", open_ask(r).map_or("", |a| &a.question)),
        Is::Refused => {
            let all: Vec<String> = failed(r).map(asked).collect();
            format!("{} refused {}", refuser(r), all.join(", "))
        }
        Is::Recurred => format!("{on} fired again after the close{more}"),
        Is::Ruling if f.count > 1 => format!("{} rulings open in the doc", f.count),
        Is::Ruling => "a ruling open in the doc".into(),
        Is::Due => format!("the wait on {on} is over"),
        Is::Waiting => match r.waiting.as_ref().and_then(|w| w.until.as_ref()) {
            Some(u) if u != on => format!("waiting on {on} until {u}"),
            _ => format!("waiting on {on}"),
        },
        Is::Differs => {
            let all: Vec<String> = (r.drift.iter())
                .map(|d| match (&d.rule, d.field.as_str()) {
                    (Some(rule), f) => format!("“{rule}”, but its {f} is {}", d.have),
                    (None, "description") => "its description is older than the doc".into(),
                    (None, f) => format!("its {f} is {}, not {}", d.have, d.want),
                })
                .collect();
            all.join(", ")
        }
        Is::DocLeft => "its doc is still there".into(),
        Is::Merged => "all its PRs are merged".into(),
        is => format!("{on}{more} {}", is.words()),
    }
}

/// The whole row in words: where it stands, then what is true of it.
pub fn summary(r: &Row) -> String {
    let status = match (&r.closed, r.phase) {
        (Some(c), _) if r.status == Status::Closed => c.outcome.name().to_lowercase(),
        (_, Some(p)) if r.status != Status::Approval => p.name().to_lowercase(),
        _ => r.status.words().into(),
    };
    let claim = (r.claim.as_ref().filter(|c| !c.stale)).map(|c| format!("{} is on it", c.actor));
    let facts = r.facts.iter().map(|f| words(r, f));
    let all: Vec<String> = Some(status).into_iter().chain(claim).chain(facts).collect();
    all.join(" · ")
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A row with nothing on it.
    pub fn row(id: i64) -> Row {
        Row {
            id,
            rev: 1,
            key: Some(format!("PA-{id}")),
            url: None,
            title: "t".into(),
            kind: "task".into(),
            status: Status::Todo,
            stage: None,
            phase: Some(Phase::Todo),
            priority: None,
            assignee: None,
            mine: true,
            parent: None,
            facts: vec![],
            prs: vec![],
            drift: vec![],
            claim: None,
            asks: vec![],
            ops: vec![],
            sentry: vec![],
            signals: vec![],
            links: vec![],
            brief: String::new(),
            seen: vec![],
            waiting: None,
            closed: None,
            unread: false,
            updated_at: "2026-12-23T00:00:00Z".into(),
        }
    }

    pub fn fact(is: Is, target: &str) -> Fact {
        Fact {
            is,
            target: Some(target.into()),
            url: None,
            count: 1,
        }
    }

    fn ask(id: i64, answer: Option<&str>) -> Ask {
        Ask {
            id,
            item_id: 1,
            at: String::new(),
            by: "claude".into(),
            question: "?".into(),
            options: vec!["A".into()],
            default: Some("A".into()),
            answer: answer.map(Into::into),
            answered_at: None,
        }
    }

    #[test]
    fn a_reply_goes_to_its_own_question_or_nowhere() {
        let mut r = row(1);
        r.asks = vec![ask(7, None)];
        assert_eq!(to_answer(Some(&r), 7).map(|a| a.id), Ok(7));
        // Answered meanwhile, and another one asked.
        r.asks = vec![ask(7, Some("B")), ask(8, None)];
        let why = to_answer(Some(&r), 7).unwrap_err();
        assert!(why.contains("already answered “B”"), "{why}");
        assert!(to_answer(Some(&r), 9).is_err());
        assert!(to_answer(None, 7).is_err());
    }

    #[test]
    fn what_the_digits_answer_changes_with_the_ask_only() {
        let mut r = row(1);
        r.asks = vec![ask(7, None)];
        let was = target(Some(&r));
        r.updated_at = "later".into();
        r.facts = vec![fact(Is::Approved, "x#1")];
        assert_eq!(target(Some(&r)), was);
        // The same words in another question are another question.
        r.asks = vec![ask(8, None)];
        assert_ne!(target(Some(&r)), was);
        assert_ne!(target(None), was);
    }

    #[test]
    fn a_row_says_what_is_so_and_not_what_to_do() {
        let mut r = row(1);
        r.phase = Some(Phase::Review);
        r.drift = vec![Drift {
            field: "priority".into(),
            have: "Medium".into(),
            want: "High".into(),
            fix: Some(Write::Priority(Priority::High)),
            rule: Some("The doc sets the priority".into()),
        }];
        r.facts = vec![fact(Is::Differs, "priority"), fact(Is::CiFailing, "a#2")];
        assert_eq!(
            summary(&r),
            "in review · “The doc sets the priority”, but its priority is Medium · a#2 CI failing"
        );
    }

    #[test]
    fn a_refused_write_names_both_values() {
        let op = Op {
            id: 3,
            item_id: 1,
            target: None,
            tries: 1,
            actor: "web".into(),
            at: String::new(),
            write: Write::Status(Phase::Done),
            from: Some(Write::Status(Phase::Todo)),
            state: OpState::Failed,
            error: None,
        };
        assert_eq!(asked(&op), "status To do → Done");
    }
}
