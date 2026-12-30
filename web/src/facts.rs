//! What a row says of itself, and the keys for it.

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
        Some((_, Some(said))) => Err(format!("not sent; answered: {said}")),
        Some((a, None)) => Ok(a),
    }
}

pub fn first_name(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or(name)
}

/// PRs that can be said to be ready for approval, and those said to be.
pub fn markable(r: &Row) -> (Vec<&RowPr>, Vec<&RowPr>) {
    (r.prs.iter())
        .filter(|p| p.mark.is_some() && !p.is.contains(&Is::Approved))
        .partition(|p| !p.is.contains(&Is::Ready))
}

/// Your PRs that are drafts, and those open for review.
pub fn draftable(r: &Row) -> (Vec<&RowPr>, Vec<&RowPr>) {
    (r.prs.iter())
        .filter(|p| p.mine && p.pr.state.live())
        .partition(|p| p.pr.state == PrState::Draft)
}

/// A ticket that the doc names and can't have: another doc has it, or it doesn't exist.
pub fn misnamed(r: &Row) -> Option<&Drift> {
    (r.drift.iter()).find(|d| r.key.is_none() && d.field == "ticket" && d.have != "none")
}

/// The key that shows more of a fact, or settles it.
pub fn key(r: &Row, is: Is) -> Option<Act> {
    Some(match is {
        Is::Question => Act::Reply,
        Is::Untold => Act::Prompt,
        Is::Refused => Act::Retry,
        Is::Recurred => Act::GoSentry,
        Is::Due | Is::Waiting => Act::Hold,
        Is::Differs if misnamed(r).is_some() => Act::GoDoc,
        Is::Differs if r.key.is_none() => Act::Ticket,
        Is::Differs
            if r.drift
                .iter()
                .any(|d| d.fix.is_some() || d.field == "description") =>
        {
            Act::Diff
        }
        _ => return None,
    })
}

/// What a message about a row was said of: when this changes, the message is old.
pub type Shape = (Option<Phase>, Vec<Fact>);

pub fn shape(r: Option<&Row>) -> Shape {
    r.map_or((None, vec![]), |r| (r.phase, r.facts.clone()))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A row with nothing on it.
    pub fn row(id: i64) -> Row {
        Row {
            id,
            number: Some(id),
            rev: 1,
            key: Some(format!("PA-{id}")),
            url: None,
            title: "t".into(),
            kind: "task".into(),
            status: Status::Todo,
            stage: None,
            doc: None,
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
        assert!(why.contains("answered: B"), "{why}");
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
}
