use super::*;
use serde_json::json;

const NOW: &str = "2026-12-23T12:00:00.000Z";

fn me() -> Me {
    Me {
        jira: Some(person("me")),
        github: Some("me".into()),
    }
}

fn person(id: &str) -> Person {
    Person {
        id: id.into(),
        name: format!("{id} name"),
    }
}

fn item() -> Item {
    Item {
        id: 1,
        rev: 1,
        board_id: 1,
        title: "local title".into(),
        brief: String::new(),
        waiting: None,
        closed: None,
        ticket: None,
        doc: None,
        pr: None,
        deleted: false,
        created_at: "2026-12-01T00:00:00.000Z".into(),
        updated_at: "2026-12-01T00:00:00.000Z".into(),
        updated_by: "web".into(),
        links: vec![],
    }
}

fn ticket(key: &str, phase: Phase) -> Ticket {
    Ticket {
        key: key.into(),
        url: format!("https://j/{key}"),
        title: format!("{key} title"),
        phase,
        status: phase.name().into(),
        issue_type: "task".into(),
        priority: Some(Priority::Medium),
        assignee: Some(person("me")),
        parent: None,
        labels: vec![],
        description: String::new(),
        comments: vec![],
        updated_at: "2026-12-20T00:00:00.000Z".into(),
    }
}

fn doc(name: &str, stage: Stage, key: Option<&str>) -> Doc {
    Doc {
        root: "/r".into(),
        path: format!("feature/{name}.md"),
        name: name.into(),
        stage,
        title: format!("{name} doc"),
        ticket: key.map(Into::into),
        priority: Some(Priority::Medium),
        lede: "Lede.".into(),
        status: "built".into(),
        next: String::new(),
        rulings: vec![],
        prs: vec![],
        url: Some("https://h/feature/x.md".into()),
    }
}

/// An open PR of mine on the default branch, green, needing review.
fn pr(number: u64, title: &str) -> Pr {
    Pr {
        owner: "o".into(),
        repo: "r".into(),
        number,
        url: format!("https://g/{number}"),
        title: title.into(),
        author: "me".into(),
        state: PrState::Open,
        ci: Ci::Pass,
        review: Review::Required,
        threads: 0,
        conflict: false,
        base: "main".into(),
        head: format!("b{number}"),
        on_default: true,
        reviewers: vec![],
        requested: vec![],
        additions: 0,
        deletions: 0,
        updated_at: "2026-12-20T00:00:00.000Z".into(),
    }
}

fn on(mut p: Pr, base: u64) -> Pr {
    p.base = format!("b{base}");
    p.on_default = false;
    p.review = Review::None;
    p
}

fn row(item: &Item, local: Local, synced: bool, remotes: &[Remote]) -> Row {
    let me = me();
    World::new(&me, synced, remotes, NOW).row(item, local, false)
}

fn moves(r: &Row) -> Vec<(Turn, Verb)> {
    r.next.iter().map(|n| (n.turn, n.verb)).collect()
}

fn with_ticket(key: &str) -> Item {
    Item {
        ticket: Some(key.into()),
        ..item()
    }
}

fn link(kind: &str, reference: serde_json::Value) -> Link {
    Link {
        id: 1,
        item_id: 1,
        rev: 1,
        kind: kind.into(),
        reference,
        url: "https://l".into(),
        label: None,
        created_at: String::new(),
        channel_name: None,
    }
}

#[test]
fn a_pr_says_whose_move_it_is() {
    type Edit = fn(&mut Pr);
    let cases: [(Edit, Turn, Verb); 9] = [
        (|_| {}, Turn::Others, Verb::Review),
        (|p| p.review = Review::Approved, Turn::You, Verb::Merge),
        // No branch protection asks for a review.
        (|p| p.review = Review::None, Turn::You, Verb::Merge),
        (|p| p.ci = Ci::Fail, Turn::You, Verb::FixCi),
        (|p| p.state = PrState::Draft, Turn::You, Verb::Finish),
        (|p| p.review = Review::Changes, Turn::You, Verb::Address),
        // Approval doesn't settle a thread someone opened.
        (
            |p| (p.review, p.threads) = (Review::Approved, 2),
            Turn::You,
            Verb::Address,
        ),
        // Nothing else can be done about a PR that doesn't apply.
        (
            |p| (p.conflict, p.ci) = (true, Ci::Fail),
            Turn::You,
            Verb::Rebase,
        ),
        (|p| p.author = "ana".into(), Turn::Others, Verb::Theirs),
    ];
    for (edit, turn, verb) in cases {
        let mut p = pr(1, "PA-1: x");
        edit(&mut p);
        let r = row(
            &with_ticket("PA-1"),
            Local::default(),
            true,
            &[
                Remote::Ticket(ticket("PA-1", Phase::Review)),
                Remote::Pr(p.clone()),
            ],
        );
        assert_eq!(moves(&r)[0], (turn, verb), "{p:?}");
    }
}

#[test]
fn someone_elses_pr_that_asks_for_you_is_yours() {
    let mut p = pr(1, "PA-1: x");
    p.author = "ana".into();
    p.requested = vec!["me".into()];
    let mut t = ticket("PA-1", Phase::Review);
    t.assignee = Some(person("ana"));
    let r = row(
        &with_ticket("PA-1"),
        Local::default(),
        true,
        &[Remote::Ticket(t), Remote::Pr(p)],
    );
    assert_eq!(
        moves(&r),
        [(Turn::You, Verb::ReviewPr), (Turn::Others, Verb::Theirs)]
    );
}

#[test]
fn stacked_prs_wait_and_inherit_the_ticket() {
    let remotes = [
        Remote::Ticket(ticket("PA-1", Phase::Review)),
        Remote::Pr(on(pr(3, "part three"), 2)),
        Remote::Pr(on(pr(2, "part two"), 1)),
        Remote::Pr(pr(1, "PA-1: part one")),
        Remote::Pr(pr(9, "PA-9: other")),
    ];
    let r = row(&with_ticket("PA-1"), Local::default(), true, &remotes);
    let order: Vec<_> = r.prs.iter().map(|p| (p.pr.number, p.stacked_on)).collect();
    assert_eq!(order, [(1, None), (2, Some(1)), (3, Some(2))]);
    assert_eq!(
        moves(&r),
        [(Turn::Others, Verb::Review), (Turn::Others, Verb::Stacked)]
    );
    assert_eq!(r.next[1].count, 2);
}

#[test]
fn branches_that_name_each_other_dont_hang() {
    let mut a = on(pr(1, "x"), 2);
    a.head = "b1".into();
    let b = on(pr(2, "y"), 1);
    let mut i = item();
    i.pr = Some(pr(1, "").id().key());
    let r = row(&i, Local::default(), true, &[Remote::Pr(a), Remote::Pr(b)]);
    assert!(!r.prs.is_empty());
}

#[test]
fn a_claim_puts_the_work_in_an_agents_hands_until_it_goes_stale() {
    let mut p = pr(1, "PA-1: x");
    p.ci = Ci::Fail;
    let mut q = pr(2, "PA-1: y");
    q.review = Review::Approved;
    let remotes = [
        Remote::Ticket(ticket("PA-1", Phase::Review)),
        Remote::Pr(p),
        Remote::Pr(q),
    ];
    let claim = |stale| Local {
        claim: Some(Claim {
            actor: "claude".into(),
            session: "s".into(),
            place: "wt".into(),
            at: NOW.into(),
            beat: NOW.into(),
            stale,
        }),
        ..Default::default()
    };
    let r = row(&with_ticket("PA-1"), claim(false), true, &remotes);
    // Merging stays yours.
    assert_eq!(
        moves(&r),
        [
            (Turn::You, Verb::Merge),
            (Turn::Agents, Verb::FixCi),
            (Turn::Agents, Verb::Working)
        ]
    );
    let r = row(&with_ticket("PA-1"), claim(true), true, &remotes);
    assert_eq!(
        moves(&r),
        [(Turn::You, Verb::Merge), (Turn::You, Verb::FixCi)]
    );
}

#[test]
fn the_doc_leads_and_the_ticket_follows() {
    let mut d = doc("x", Stage::Feature, Some("PA-1"));
    d.priority = Some(Priority::High);
    let i = Item {
        doc: Some("x".into()),
        ..with_ticket("PA-1")
    };
    let t = |phase| Remote::Ticket(ticket("PA-1", phase));
    let drift = |r: &Row| -> Vec<(String, String)> {
        (r.drift.iter().map(|d| (d.field.clone(), d.want.clone()))).collect()
    };
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());

    let r = row(
        &i,
        Local::default(),
        true,
        &[t(Phase::Todo), Remote::Doc(d.clone())],
    );
    assert_eq!(
        (r.title.as_str(), r.priority),
        ("x doc", Some(Priority::High))
    );
    assert_eq!(
        drift(&r),
        [pair("status", "In progress"), pair("priority", "High")]
    );
    assert_eq!(
        moves(&r),
        [(Turn::You, Verb::Start), (Turn::You, Verb::Sync)]
    );

    d.priority = None;
    let with_pr = [
        t(Phase::Progress),
        Remote::Doc(d.clone()),
        Remote::Pr(pr(1, "PA-1: x")),
    ];
    assert_eq!(
        drift(&row(&i, Local::default(), true, &with_pr)),
        [pair("status", "In review")]
    );

    // In review with no PR of mine in sight: perhaps someone else's. Not moved back.
    let r = row(
        &i,
        Local::default(),
        true,
        &[t(Phase::Review), Remote::Doc(d.clone())],
    );
    assert!(r.drift.is_empty(), "{:?}", r.drift);

    // The description counts only once brd has pushed one, and only when the doc has moved on.
    let pushed = |h: String| Local {
        pushed: Some(h),
        ..Default::default()
    };
    let remotes = [t(Phase::Progress), Remote::Doc(d.clone())];
    assert!(
        row(&i, pushed(hash(&project(&d))), true, &remotes)
            .drift
            .is_empty()
    );
    let r = row(&i, pushed(hash("before")), true, &remotes);
    assert_eq!(r.drift[0].fix, Some(Write::Description(project(&d))));
}

#[test]
fn an_epic_starts_with_its_first_ticket() {
    let mut t = ticket("PA-1", Phase::Todo);
    t.issue_type = "epic".into();
    let me = me();
    let remotes = [Remote::Ticket(t)];
    let w = World::new(&me, true, &remotes, NOW);
    let r = w.row(&with_ticket("PA-1"), Local::default(), true);
    assert_eq!(r.drift[0].fix, Some(Write::Status(Phase::Progress)));
    let r = w.row(&with_ticket("PA-1"), Local::default(), false);
    assert_eq!(moves(&r), [(Turn::Queue, Verb::Queued)]);
}

#[test]
fn finished_work_is_closed_out_then_folded_then_gone() {
    let i = Item {
        doc: Some("x".into()),
        ..with_ticket("PA-1")
    };
    let mut merged = pr(1, "PA-1: x");
    merged.state = PrState::Merged;
    let t = |phase| Remote::Ticket(ticket("PA-1", phase));
    let d = Remote::Doc(doc("x", Stage::Feature, Some("PA-1")));
    let r = row(
        &i,
        Local::default(),
        true,
        &[t(Phase::Review), d.clone(), Remote::Pr(merged)],
    );
    assert_eq!(moves(&r), [(Turn::You, Verb::CloseOut)]);
    let r = row(&i, Local::default(), true, &[t(Phase::Done), d]);
    assert_eq!(moves(&r), [(Turn::You, Verb::Fold)]);
    let r = row(&i, Local::default(), true, &[t(Phase::Done)]);
    assert_eq!(moves(&r), [(Turn::Closed, Verb::Closed)]);
}

#[test]
fn a_close_you_havent_seen_asks_for_a_look() {
    let i = Item {
        closed: Some(Closed {
            outcome: Outcome::Fixed,
            to: None,
            at: Some("2026-12-10T00:00:00.000Z".into()),
        }),
        links: vec![link("sentry", json!({"id": "A-1", "resource": "issue"}))],
        ..item()
    };
    let local = |acked: Option<&str>| Local {
        news_at: Some("2026-12-10T00:00:00.000Z".into()),
        acked_at: acked.map(Into::into),
        ..Default::default()
    };
    let fired = |at: &str| {
        Remote::Sentry(Sentry {
            id: "A-1".into(),
            url: "https://s".into(),
            title: "boom".into(),
            status: "unresolved".into(),
            count: 3,
            first_seen: String::new(),
            last_seen: at.into(),
        })
    };
    let before = fired("2026-12-09T00:00:00.000Z");
    let after = fired("2026-12-11T00:00:00.000Z");
    let r = row(&i, local(None), false, std::slice::from_ref(&before));
    assert_eq!(moves(&r), [(Turn::You, Verb::Check)]);
    assert_eq!(r.next[0].target.as_deref(), Some("fixed"));

    let seen = Some("2026-12-10T12:00:00.000Z");
    let r = row(&i, local(seen), false, std::slice::from_ref(&before));
    assert_eq!(moves(&r), [(Turn::Closed, Verb::Closed)]);
    // It fires again after you saw it closed, and stops asking once you have seen that too.
    let r = row(&i, local(seen), false, std::slice::from_ref(&after));
    assert_eq!(moves(&r), [(Turn::You, Verb::Recurred)]);
    let r = row(&i, local(Some("2026-12-12T00:00:00.000Z")), false, &[after]);
    assert_eq!(moves(&r), [(Turn::Closed, Verb::Closed)]);
}

#[test]
fn acknowledged_is_quiet_until_news_but_a_question_never_is() {
    let remotes = [Remote::Ticket(ticket("PA-1", Phase::Progress))];
    let i = with_ticket("PA-1");
    let local = |news: &str| Local {
        acked_at: Some("2026-12-10T00:00:00.000Z".into()),
        news_at: Some(news.into()),
        ..Default::default()
    };
    let r = row(&i, local("2026-12-09T00:00:00.000Z"), true, &remotes);
    assert!(r.quiet && !r.unread);
    let r = row(&i, local("2026-12-11T00:00:00.000Z"), true, &remotes);
    assert!(!r.quiet && r.unread);

    // News at a source counts like news here.
    let me = me();
    let mut w = World::new(&me, true, &remotes, NOW);
    w.news
        .insert(ticket_key("PA-1"), "2026-12-11T00:00:00.000Z".into());
    assert!(!w.row(&i, local("2026-12-09T00:00:00.000Z"), false).quiet);

    let mut asked = local("2026-12-09T00:00:00.000Z");
    asked.asks = vec![Ask {
        id: 1,
        item_id: 1,
        at: "2026-12-08T00:00:00.000Z".into(),
        by: "claude".into(),
        question: "?".into(),
        options: vec![],
        default: None,
        answer: None,
        answered_at: None,
    }];
    let r = row(&i, asked, true, &remotes);
    assert!(!r.quiet);
    assert_eq!(moves(&r)[0], (Turn::You, Verb::Answer));
}

#[test]
fn waiting_holds_everything_until_its_date() {
    let hold = |until: &str| Item {
        waiting: Some(Waiting {
            on: Some("Ana".into()),
            until: Some(until.into()),
        }),
        ..item()
    };
    let r = row(&hold("2026-12-24"), Local::default(), false, &[]);
    assert_eq!(moves(&r), [(Turn::Others, Verb::Wait)]);
    let r = row(&hold("2026-12-23"), Local::default(), false, &[]);
    assert_eq!(moves(&r), [(Turn::You, Verb::Chase)]);
}

#[test]
fn a_write_shows_at_once_and_a_failed_one_asks() {
    let i = with_ticket("PA-1");
    let remotes = [Remote::Ticket(ticket("PA-1", Phase::Todo))];
    let op = |state| Local {
        ops: vec![Op {
            id: 1,
            item_id: 1,
            target: Some("PA-1".into()),
            tries: 1,
            actor: "web".into(),
            at: NOW.into(),
            write: Write::Status(Phase::Progress),
            from: Some(Write::Status(Phase::Todo)),
            state,
            error: None,
        }],
        ..Default::default()
    };
    assert_eq!(
        row(&i, op(OpState::Sending), true, &remotes).phase,
        Some(Phase::Progress)
    );
    let r = row(&i, op(OpState::Failed), true, &remotes);
    assert_eq!(
        (r.phase, moves(&r)[0]),
        (Some(Phase::Todo), (Turn::You, Verb::Retry))
    );
}

#[test]
fn only_an_open_tracks_ruling_is_your_turn() {
    let mut d = doc("x", Stage::Feature, Some("PA-1"));
    d.rulings = vec!["whether it stays".into()];
    let i = Item {
        doc: Some("x".into()),
        ..with_ticket("PA-1")
    };
    let first = |stage, phase| {
        let mut d = d.clone();
        d.stage = stage;
        let t = Remote::Ticket(ticket("PA-1", phase));
        moves(&row(&i, Local::default(), true, &[t, Remote::Doc(d)]))[0].1
    };
    assert_eq!(first(Stage::Feature, Phase::Progress), Verb::Answer);
    assert_ne!(first(Stage::Backlog, Phase::Todo), Verb::Answer);
    assert_eq!(first(Stage::Feature, Phase::Done), Verb::Fold);
}

#[test]
fn hash_ignores_what_jira_does_to_markup() {
    assert_eq!(hash("**a** b\n\nc"), hash("a  b c"));
    assert_ne!(hash("retries: 1–3"), hash("retries: 13"));
    assert_ne!(hash("a b"), hash("a d"));
}

#[test]
fn filters_combine() {
    let mut t = ticket("PA-1", Phase::Review);
    t.issue_type = "epic".into();
    let r = row(
        &with_ticket("PA-1"),
        Local::default(),
        true,
        &[Remote::Ticket(t)],
    );
    for (q, want) in [
        ("", true),
        ("pa-1 title", true),
        ("is:epic turn:queue", true),
        ("is:epic turn:you", false),
        ("who:me", true),
        ("nope", false),
        ("#1", true),
    ] {
        assert_eq!(Filter::parse(q).matches(&r), want, "{q}");
    }
}

#[test]
fn merged_work_on_an_unstarted_ticket_is_closed_out_unless_it_is_shelved() {
    let mut merged = pr(1, "PA-1: x");
    merged.state = PrState::Merged;
    let t = Remote::Ticket(ticket("PA-1", Phase::Todo));
    let r = row(
        &with_ticket("PA-1"),
        Local::default(),
        true,
        &[t.clone(), Remote::Pr(merged.clone())],
    );
    assert_eq!(moves(&r), [(Turn::You, Verb::CloseOut)]);
    let i = Item {
        doc: Some("x".into()),
        ..with_ticket("PA-1")
    };
    let d = Remote::Doc(doc("x", Stage::Backlog, Some("PA-1")));
    let r = row(&i, Local::default(), true, &[t, d, Remote::Pr(merged)]);
    assert_eq!(moves(&r), [(Turn::Queue, Verb::Queued)]);
}

#[test]
fn your_failing_pr_on_someone_elses_ticket_is_yours() {
    let mut t = ticket("PA-1", Phase::Review);
    t.assignee = Some(person("ana"));
    let mut p = pr(1, "PA-1: x");
    p.ci = Ci::Fail;
    let r = row(
        &with_ticket("PA-1"),
        Local::default(),
        true,
        &[Remote::Ticket(t), Remote::Pr(p)],
    );
    assert_eq!(
        moves(&r),
        [(Turn::You, Verb::FixCi), (Turn::Others, Verb::Theirs)]
    );
}
