//! What Space does to a row, and how to say it.

use brd_model::*;

/// The action behind a move, with the ids it was drawn with.
#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    /// Let an agent's default stand.
    Answer(i64, String),
    /// An ask without a default: type or choose.
    Reply(i64),
    Retry(Vec<i64>),
    Url(String),
    /// The track doc, on its host.
    Doc,
    /// Ask whether the ticket is done.
    Done,
    /// Without a ticket: ask how it ended.
    Close,
    Ack,
    Chase,
    /// Push the fields that disagree, never the description.
    Push,
    /// Open the diff: only the description is left to push, and that is its own choice.
    Diff,
    Show,
    Nothing,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Move {
    pub act: Do,
    pub words: String,
    /// Why the last try failed.
    pub error: Option<String>,
}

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

/// Your move, which Space makes.
pub fn yours(r: &Row) -> Option<&Next> {
    (r.next.iter()).find(|n| n.turn == Turn::You && !r.quiet)
}

pub fn mine(r: &Row) -> bool {
    yours(r).is_some()
}

/// What the keys would act on in a row, as you see it: when this changes, look again.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Target {
    item: Option<i64>,
    ask: Option<i64>,
    first: Option<Move>,
}

pub fn target(r: Option<&Row>) -> Target {
    Target {
        item: r.map(|r| r.id),
        ask: r.and_then(open_ask).map(|a| a.id),
        first: r.and_then(|r| Some(of(r, yours(r).or(r.next.first())?))),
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

/// Why marking a row seen would not quiet it.
pub fn loud(r: &Row) -> Option<&'static str> {
    if open_ask(r).is_some() {
        Some("still needs an answer")
    } else if failed(r).next().is_some() {
        Some("still has a refused write: retry it, or d drops it")
    } else if r.next.iter().any(|n| n.verb == Verb::Chase) {
        Some("is still due: w waits longer")
    } else {
        None
    }
}

pub fn first_name(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or(name)
}

pub fn of(r: &Row, n: &Next) -> Move {
    let on = n.target.as_deref().unwrap_or_default();
    let more = match n.count {
        0 | 1 => String::new(),
        c => format!(", {} more", c - 1),
    };
    let link = || n.url.clone().map_or(Do::Show, Do::Url);
    let mut error = None;
    let (act, words) = match n.verb {
        _ if n.turn != Turn::You => (Do::Nothing, waits(r, n)),
        Verb::Answer => match open_ask(r) {
            Some(Ask {
                id,
                default: Some(d),
                ..
            }) => (Do::Answer(*id, d.clone()), format!("answer “{d}”")),
            Some(a) => (Do::Reply(a.id), format!("answer {on}")),
            None => (
                n.url.clone().map_or(Do::Doc, Do::Url),
                match n.count {
                    0 | 1 => format!("open {on} to rule on it"),
                    c => format!("open {on} to rule on {c} questions"),
                },
            ),
        },
        Verb::Retry => {
            let ops: Vec<&Op> = failed(r).collect();
            error = ops.first().and_then(|o| o.error.clone());
            let what: Vec<String> = ops
                .iter()
                .map(|o| match &o.write {
                    Write::Comment(_) => "the comment".into(),
                    Write::Create(_) => "creating the ticket".into(),
                    w => format!("{} {}", w.field(), w.text()),
                })
                .collect();
            // Trying a description again could overwrite what was written there since.
            if ops.iter().any(|o| matches!(o.write, Write::Description(_))) {
                (Do::Diff, "look at the description again".into())
            } else {
                (
                    Do::Retry(ops.iter().map(|o| o.id).collect()),
                    format!("retry {}", what.join(", ")),
                )
            }
        }
        Verb::Recurred => (link(), format!("open {on} in Sentry{more}: it fired again")),
        Verb::Merge => (link(), format!("open {on} to merge it{more}")),
        Verb::FixCi => (link(), format!("open {on}: CI fails{more}")),
        Verb::Rebase => (link(), format!("open {on}: it conflicts{more}")),
        Verb::Address => (link(), format!("open {on}: review to address{more}")),
        Verb::ReviewPr => (link(), format!("open {on} to review it{more}")),
        Verb::Finish => (link(), format!("open draft {on}{more}")),
        Verb::CloseOut if r.key.is_some() => (Do::Done, "close out: its PRs landed".into()),
        Verb::CloseOut => (Do::Close, "close: its PRs landed".into()),
        Verb::Fold => (
            Do::Doc,
            format!("open {on} to fold it: the ticket is closed"),
        ),
        Verb::Chase => (Do::Chase, format!("chase {on}, or wait longer")),
        Verb::Check => (
            Do::Ack,
            match Outcome::parse(on) {
                Some(o) => format!("mark seen: {}", o.name().to_lowercase()),
                None => "mark seen: closed".into(),
            },
        ),
        Verb::Start if r.stage.is_some() => (Do::Doc, "open the doc and start".into()),
        Verb::Start => (
            r.url.clone().map_or(Do::Show, Do::Url),
            "open the ticket and start".into(),
        ),
        Verb::PickUp => (Do::Show, "look into it".into()),
        Verb::Sync => {
            let set: Vec<String> = (fields(r))
                .map(|d| format!("{} {} → {}", d.field, d.have, d.want).to_lowercase())
                .collect();
            if set.is_empty() {
                (Do::Diff, "see what the doc changes in Jira".into())
            } else {
                (Do::Push, format!("set {} in Jira", set.join(", ")))
            }
        }
        _ => (Do::Show, n.verb.words().into()),
    };
    Move { act, words, error }
}

/// Where it is, when there is nothing for you to do.
fn waits(r: &Row, n: &Next) -> String {
    let on = n.target.as_deref().unwrap_or_default();
    let more = match n.count {
        0 | 1 => String::new(),
        c => format!(" and {} more", c - 1),
    };
    let agent = || {
        r.claim
            .as_ref()
            .map_or("an agent".into(), |c| c.actor.clone())
    };
    match n.verb {
        Verb::Working => format!("{} is on it", agent()),
        Verb::FixCi => format!("{} has {on}{more}: CI fails", agent()),
        Verb::Rebase => format!("{} has {on}{more}: conflict", agent()),
        Verb::Address => format!("{} has {on}{more}: review to address", agent()),
        Verb::Finish => format!("{} has draft {on}{more}", agent()),
        Verb::Fold | Verb::CloseOut | Verb::Start | Verb::PickUp => {
            format!("{} has it: {}", agent(), n.verb.words())
        }
        Verb::Review => format!("{on}{more} in review"),
        Verb::Stacked => format!("{on}{more} behind another PR"),
        Verb::Wait => match r.waiting.as_ref().and_then(|w| w.until.as_ref()) {
            Some(u) if u != on => format!("waiting on {on} until {u}"),
            _ => format!("waiting on {on}"),
        },
        Verb::Theirs => format!("with {on}"),
        Verb::Held => "designed, held behind its trigger".into(),
        Verb::Closed => match &r.closed {
            Some(c) => c.outcome.name().to_lowercase(),
            None => "closed".into(),
        },
        v => v.words().into(),
    }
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
            stage: None,
            phase: Some(Phase::Todo),
            priority: None,
            assignee: None,
            mine: true,
            parent: None,
            next: vec![],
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
            quiet: false,
            updated_at: "2026-12-23T00:00:00Z".into(),
        }
    }

    pub fn next(turn: Turn, verb: Verb, target: &str) -> Next {
        Next {
            turn,
            verb,
            target: Some(target.into()),
            url: None,
            count: 1,
            since: None,
        }
    }

    #[test]
    fn a_rulings_doc_is_opened_not_answered() {
        let mut n = next(Turn::You, Verb::Answer, "drafts");
        n.url = Some("https://x/drafts.md".into());
        assert_eq!(of(&row(1), &n).act, Do::Url("https://x/drafts.md".into()));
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
    fn what_a_key_would_do_changes_with_the_ask_and_the_move_only() {
        let mut r = row(1);
        r.asks = vec![ask(7, None)];
        r.next = vec![next(Turn::You, Verb::Answer, "claude")];
        let was = target(Some(&r));
        r.updated_at = "later".into();
        r.title = "renamed".into();
        assert_eq!(target(Some(&r)), was);
        // The same words in another question are another question.
        r.asks = vec![ask(8, None)];
        assert_ne!(target(Some(&r)), was);
        r.asks = vec![ask(7, Some("A"))];
        r.next = vec![next(Turn::You, Verb::Merge, "x#1")];
        assert_ne!(target(Some(&r)), was);
        assert_ne!(target(None), was);
    }

    #[test]
    fn a_question_is_not_done_with_by_looking() {
        let mut r = row(1);
        assert_eq!(loud(&r), None);
        r.asks = vec![ask(7, None)];
        assert_eq!(loud(&r), Some("still needs an answer"));
    }

    #[test]
    fn a_default_stands_and_its_absence_asks() {
        let mut r = row(1);
        let mut ask = ask(7, None);
        let n = next(Turn::You, Verb::Answer, "claude");
        r.asks = vec![ask.clone()];
        assert_eq!(of(&r, &n).act, Do::Answer(7, "A".into()));
        ask.default = None;
        r.asks = vec![ask];
        assert_eq!(of(&r, &n).act, Do::Reply(7));
    }

    #[test]
    fn space_never_pushes_a_description() {
        let mut r = row(1);
        let n = next(Turn::You, Verb::Sync, "description");
        r.drift = vec![Drift {
            field: "description".into(),
            have: "last pushed".into(),
            want: "doc changed since".into(),
            fix: Some(Write::Description("x".into())),
        }];
        assert_eq!(of(&r, &n).act, Do::Diff);
        r.drift.push(Drift {
            field: "status".into(),
            have: "To do".into(),
            want: "In progress".into(),
            fix: Some(Write::Status(Phase::Progress)),
        });
        let m = of(&r, &n);
        assert_eq!(m.act, Do::Push);
        assert_eq!(m.words, "set status to do → in progress in Jira");
    }

    #[test]
    fn space_never_retries_a_description() {
        let mut r = row(1);
        r.ops = vec![Op {
            id: 3,
            item_id: 1,
            target: r.key.clone(),
            tries: 1,
            actor: "web".into(),
            at: String::new(),
            write: Write::Description("x".into()),
            from: None,
            state: OpState::Failed,
            error: Some("edited".into()),
        }];
        let n = next(Turn::You, Verb::Retry, "description");
        assert_eq!(of(&r, &n).act, Do::Diff);
        r.ops[0].write = Write::Status(Phase::Done);
        assert_eq!(of(&r, &n).act, Do::Retry(vec![3]));
    }

    #[test]
    fn what_agents_and_others_do_is_nothing_for_space() {
        for (turn, verb) in [
            (Turn::Agents, Verb::FixCi),
            (Turn::Others, Verb::Theirs),
            (Turn::Queue, Verb::Held),
        ] {
            assert_eq!(of(&row(1), &next(turn, verb, "x")).act, Do::Nothing);
        }
    }
}
