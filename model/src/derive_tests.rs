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
        number: Some(1),
        rev: 1,
        board_id: 1,
        title: "local title".into(),
        brief: String::new(),
        waiting: None,
        closed: None,
        ticket: None,
        doc: None,
        pr: None,
        hidden: false,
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

fn doc(name: &str, stage: &str, key: Option<&str>) -> Doc {
    Doc {
        root: "/r".into(),
        path: format!("feature/{name}.md"),
        name: name.into(),
        stage: stage.into(),
        title: format!("{name} doc"),
        ticket: key.map(Into::into),
        priority: Some(Priority::Medium),
        lede: "Lede.".into(),
        status: "built".into(),
        next: String::new(),
        body: "Lede.".into(),
        prs: vec![],
        url: Some("https://h/feature/x.md".into()),
        permalink: Some("https://h/blob/c1/feature/x.md".into()),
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
        head_sha: String::new(),
        on_default: true,
        reviewers: vec![],
        requested: vec![],
        additions: 0,
        deletions: 0,
        labels: vec![],
        written_at: "2026-12-19T00:00:00.000Z".into(),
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
    let mut w = World::new(&me, synced, remotes, NOW);
    w.rules = rules();
    w.row(item, local, false)
}

fn rules() -> Rules {
    let mut r = all_rules();
    // These two have a test of their own: elsewhere a ticket and its doc needn't match in full.
    (r.checks).retain(|c| c.title.is_none() && c.description.is_none());
    r
}

fn all_rules() -> Rules {
    let r: Rules = toml::from_str(include_str!("../../docs/tracks.toml")).unwrap();
    r.valid().unwrap()
}

fn facts(r: &Row) -> Vec<Is> {
    r.facts.iter().map(|f| f.is).collect()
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
fn a_pr_says_everything_that_is_true_of_it() {
    type Edit = fn(&mut Pr);
    let cases: [(Edit, &[Is]); 8] = [
        (|_| {}, &[Is::Out]),
        (|p| p.review = Review::Approved, &[Is::Approved]),
        (|p| p.review = Review::None, &[Is::Out]),
        (|p| p.ci = Ci::Fail, &[Is::CiFailing, Is::Out]),
        (|p| p.state = PrState::Draft, &[Is::Draft]),
        (|p| p.review = Review::Changes, &[Is::Changes, Is::Out]),
        (
            |p| (p.review, p.threads) = (Review::Approved, 2),
            &[Is::Threads, Is::Approved],
        ),
        (
            |p| (p.conflict, p.ci) = (true, Ci::Fail),
            &[Is::CiFailing, Is::Conflict, Is::Out],
        ),
    ];
    for (edit, want) in cases {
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
        assert_eq!(r.prs[0].is, want, "{p:?}");
        assert!(want.iter().all(|i| r.is(*i)), "{:?}", r.facts);
    }
}

#[test]
fn someone_elses_pr_can_ask_for_your_review() {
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
    assert_eq!(facts(&r), [Is::ReviewAsked, Is::Out]);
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
    assert_eq!(facts(&r), [Is::Out, Is::Stacked]);
    assert_eq!(r.facts[1].count, 2);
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
fn the_doc_leads_and_the_ticket_follows() {
    let mut d = doc("x", "feature", Some("PA-1"));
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
    assert_eq!((r.status, facts(&r)), (Status::Todo, vec![Is::Differs]));

    d.priority = None;
    let with_pr = [
        t(Phase::Progress),
        Remote::Doc(d.clone()),
        Remote::Pr(pr(1, "PA-1: x")),
    ];
    let r = row(&i, Local::default(), true, &with_pr);
    assert!(r.drift.is_empty(), "in progress and in review say the same");

    // In review with no PR of mine in sight: perhaps someone else's. Not moved back.
    let r = row(
        &i,
        Local::default(),
        true,
        &[t(Phase::Review), Remote::Doc(d.clone())],
    );
    assert!(r.drift.is_empty(), "{:?}", r.drift);
}

#[test]
fn a_ticket_takes_its_title_and_description_from_the_doc() {
    let i = Item {
        doc: Some("x".into()),
        ..with_ticket("PA-1")
    };
    let d = doc("x", "feature", Some("PA-1"));
    let mut t = ticket("PA-1", Phase::Progress);
    let fixes = |t: &Ticket, d: &Doc, pushed: Option<Pushed>| -> Vec<(String, Option<Write>)> {
        let (me, remotes) = (me(), [Remote::Ticket(t.clone()), Remote::Doc(d.clone())]);
        let mut w = World::new(&me, true, &remotes, NOW);
        w.rules = all_rules();
        let local = Local {
            pushed,
            ..Default::default()
        };
        let r = w.row(&i, local, false);
        r.drift.into_iter().map(|d| (d.field, d.fix)).collect()
    };
    let description = |fix| [("description".to_string(), fix)];
    let write = Some(Write::Description(project(&d)));
    assert_eq!(
        fixes(&t, &d, None),
        [
            ("title".into(), Some(Write::Title("x doc".into()))),
            ("description".into(), write.clone())
        ]
    );
    t.title = d.title.clone();

    // Someone's own words are not replaced unasked.
    t.description = "By hand.".into();
    assert_eq!(fixes(&t, &d, None), description(None));
    let last = |wanted: &str, left: &str| {
        let (wanted, left) = (hash(wanted), hash(left));
        Some(Pushed { wanted, left })
    };
    assert_eq!(
        fixes(&t, &d, last("before", "By hand.")),
        description(write)
    );
    // What Jira made of the last push is no difference.
    assert_eq!(fixes(&t, &d, last(&project(&d), "By hand.")), []);

    // An edit made in Jira since is one.
    assert_eq!(fixes(&t, &d, last(&project(&d), "ours")), description(None));

    t.description.clear();
    let cleared = last(&project(&d), &project(&d));
    assert_eq!(fixes(&t, &d, cleared), description(None));

    // Another commit is no change, but links need the host to have the doc.
    t.description = project(&d);
    let mut later = d.clone();
    later.permalink = Some("https://h/blob/c2/feature/x.md".into());
    assert_eq!(fixes(&t, &later, None), []);
    let same = last(&t.description, &t.description);
    later.permalink = None;
    later.body = "More.".into();
    assert_eq!(fixes(&t, &later, same), description(None));
}

#[test]
fn an_epic_starts_with_its_first_ticket() {
    let mut t = ticket("PA-1", Phase::Todo);
    t.issue_type = "epic".into();
    let me = me();
    let remotes = [Remote::Ticket(t)];
    let mut w = World::new(&me, true, &remotes, NOW);
    w.rules = rules();
    let r = w.row(&with_ticket("PA-1"), Local::default(), true);
    assert_eq!(r.drift[0].fix, Some(Write::Status(Phase::Progress)));
    let r = w.row(&with_ticket("PA-1"), Local::default(), false);
    assert_eq!((r.status, facts(&r)), (Status::Todo, vec![]));
}

#[test]
fn work_ends_when_its_ticket_does() {
    let i = Item {
        doc: Some("x".into()),
        ..with_ticket("PA-1")
    };
    let mut merged = pr(1, "PA-1: x");
    merged.state = PrState::Merged;
    let t = |phase| Remote::Ticket(ticket("PA-1", phase));
    let d = Remote::Doc(doc("x", "feature", Some("PA-1")));
    let r = row(
        &i,
        Local::default(),
        true,
        &[t(Phase::Review), d.clone(), Remote::Pr(merged)],
    );
    assert_eq!(r.status, Status::Progress);
    assert!(r.is(Is::Merged));
    let r = row(&i, Local::default(), true, &[t(Phase::Done), d]);
    assert_eq!((r.status, facts(&r)), (Status::Closed, vec![Is::Differs]));
    let r = row(&i, Local::default(), true, &[t(Phase::Done)]);
    assert!(r.over());
}

#[test]
fn a_close_stays_in_sight_until_seen_or_when_it_fires_again() {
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
    assert_eq!(r.status, Status::Closed);
    assert!(r.unread && facts(&r).is_empty() && !r.over());

    let seen = Some("2026-12-10T12:00:00.000Z");
    let r = row(&i, local(seen), false, std::slice::from_ref(&before));
    assert!(r.over());
    // It fires again after you saw it closed, until you have seen that too.
    let r = row(&i, local(seen), false, std::slice::from_ref(&after));
    assert_eq!((r.status, facts(&r)), (Status::Closed, vec![Is::Recurred]));
    let r = row(&i, local(Some("2026-12-12T00:00:00.000Z")), false, &[after]);
    assert!(r.over());
}

#[test]
fn seen_lasts_until_news() {
    let remotes = [Remote::Ticket(ticket("PA-1", Phase::Progress))];
    let i = with_ticket("PA-1");
    let local = |news: &str| Local {
        acked_at: Some("2026-12-10T00:00:00.000Z".into()),
        news_at: Some(news.into()),
        ..Default::default()
    };
    let r = row(&i, local("2026-12-09T00:00:00.000Z"), true, &remotes);
    assert!(!r.unread);
    let r = row(&i, local("2026-12-11T00:00:00.000Z"), true, &remotes);
    assert!(r.unread);

    // News at a source counts like news here.
    let me = me();
    let mut w = World::new(&me, true, &remotes, NOW);
    w.news
        .insert(ticket_key("PA-1"), "2026-12-11T00:00:00.000Z".into());
    assert!(w.row(&i, local("2026-12-09T00:00:00.000Z"), false).unread);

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
    assert_eq!((r.unread, facts(&r)), (false, vec![Is::Question]));
}

#[test]
fn a_wait_ends_on_its_date() {
    let hold = |until: &str| Item {
        waiting: Some(Waiting {
            on: Some("Ana".into()),
            until: Some(until.into()),
        }),
        ..item()
    };
    let r = row(&hold("2026-12-24"), Local::default(), false, &[]);
    assert_eq!((r.status, facts(&r)), (Status::Open, vec![Is::Waiting]));
    let r = row(&hold("2026-12-23"), Local::default(), false, &[]);
    assert_eq!(facts(&r), [Is::Due]);
}

#[test]
fn a_write_shows_at_once_and_a_failed_one_says_so() {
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
    assert_eq!((r.phase, facts(&r)), (Some(Phase::Todo), vec![Is::Refused]));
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
        ("is:epic status:review", true),
        ("status:in-review", true),
        ("is:epic status:to-do", false),
        ("is:approved", false),
        ("who:me", true),
        ("nope", false),
        ("#1", true),
    ] {
        assert_eq!(Filter::parse(q).matches(&r), want, "{q}");
    }
}

#[test]
fn a_doc_without_a_ticket_stands_where_its_folder_says() {
    let i = Item {
        doc: Some("x".into()),
        ..item()
    };
    for (stage, want) in [
        ("backlog", Status::Idea),
        ("design", Status::Idea),
        ("feature", Status::Open),
    ] {
        let r = row(
            &i,
            Local::default(),
            true,
            &[Remote::Doc(doc("x", stage, None))],
        );
        assert_eq!(r.status, want);
    }
}

#[test]
fn a_merged_pr_is_told_once_none_is_open() {
    let mut merged = pr(1, "PA-1: x");
    merged.state = PrState::Merged;
    let t = Remote::Ticket(ticket("PA-1", Phase::Review));
    let merged = Remote::Pr(merged);
    let all = [t, merged, Remote::Pr(pr(2, "PA-1: y"))];
    let told = |n| row(&with_ticket("PA-1"), Local::default(), true, &all[..n]).is(Is::Merged);
    assert!(told(2) && !told(3));
}

#[test]
fn what_goes_against_a_rule_quotes_it_and_offers_only_what_it_sets() {
    let i = Item {
        doc: Some("x".into()),
        ..with_ticket("PA-1")
    };
    let first = |stage: &str, phase| {
        let t = Remote::Ticket(ticket("PA-1", phase));
        let d = Remote::Doc(doc("x", stage, Some("PA-1")));
        let r = row(&i, Local::default(), true, &[t, d]);
        assert!(r.drift.len() < 2, "one rule at a time: {:?}", r.drift);
        r.drift
            .first()
            .map(|d| (d.rule.clone().unwrap(), d.fix.clone()))
    };
    let (rule, fix) = first("feature", Phase::Todo).unwrap();
    assert_eq!(rule, "An open track's ticket is in progress");
    assert_eq!(fix, Some(Write::Status(Phase::Progress)));
    // The doc is what should move.
    let (rule, fix) = first("backlog", Phase::Progress).unwrap();
    assert_eq!(
        (rule.as_str(), fix),
        ("A track that has started moves to feature/", None)
    );
    // Nor does brd offer to open a closed ticket again.
    let (rule, fix) = first("feature", Phase::Done).unwrap();
    assert!(rule.starts_with("The doc of a closed ticket") && fix.is_none());
    assert_eq!(first("design", Phase::Review), None);
}

#[test]
fn without_rules_nothing_is_wrong() {
    let mut d = doc("x", "feature", Some("PA-1"));
    d.priority = Some(Priority::High);
    let remotes = [Remote::Ticket(ticket("PA-1", Phase::Todo)), Remote::Doc(d)];
    let i = Item {
        doc: Some("x".into()),
        ..with_ticket("PA-1")
    };
    let me = me();
    let r = World::new(&me, true, &remotes, NOW).row(&i, Local::default(), false);
    assert!(r.drift.is_empty() && r.facts.is_empty());
}

#[test]
fn a_prs_ticket_comes_from_where_the_rules_say() {
    let me = me();
    let of = |rules: Rules, p: Pr, below: &[Pr]| {
        let all: Vec<Remote> = below.iter().cloned().chain([p]).map(Remote::Pr).collect();
        let mut w = World::new(&me, true, &all, NOW);
        w.rules = rules;
        let p = *w.prs.last().unwrap();
        w.ticket_of(p)
    };
    let branch = |title: &str, head: &str| Pr {
        head: head.into(),
        ..pr(5, title)
    };
    let key = |k: &str| Some(k.to_string());
    assert_eq!(of(rules(), branch("PA-1: x", "pa-2-x"), &[]), key("PA-1"));
    assert_eq!(of(rules(), branch("Fix x (PA-1)", "x"), &[]), key("PA-1"));
    assert_eq!(of(rules(), branch("x", "jaan/pa-2-x"), &[]), key("PA-2"));
    assert_eq!(of(rules(), branch("NEG-3: x", "x"), &[]), key("NEG-3"));
    assert_eq!(of(rules(), branch("Use SHA-256 in SPA-2", "x"), &[]), None);
    let below = [pr(1, "PA-1: x")];
    assert_eq!(of(rules(), on(pr(5, "y"), 1), &below), key("PA-1"));
    let mut first = rules();
    first.pull_requests.ticket_from = vec![TicketFrom::Stack, TicketFrom::Title];
    assert_eq!(of(first, on(pr(5, "PA-2: y"), 1), &below), key("PA-1"));
    let mut own = rules();
    own.pull_requests.ticket_from = vec![TicketFrom::Title];
    assert_eq!(of(own, on(branch("y", "pa-2"), 1), &below), None);
}

#[test]
fn a_board_leaves_the_project_and_the_label_to_the_rules() {
    let of = |v| -> Sources {
        let mut s = serde_json::from_value(v).unwrap();
        rules().fill(&mut s);
        s
    };
    let j = of(json!({"docs": {"root": "/r"}, "jira": {"site": "j"}}))
        .jira
        .unwrap();
    assert_eq!(
        (j.project.as_deref(), j.labels),
        (Some("PA"), vec!["checkout-redesign".into()])
    );
    assert!(
        j.jql
            .unwrap()
            .starts_with("labels = \"checkout-redesign\" AND")
    );
    let own = json!({"docs": {"root": "/r"}, "jira": {"site": "j", "project": "X", "jql": "y"}});
    let j = of(own).jira.unwrap();
    assert_eq!(
        (j.project.as_deref(), j.jql.as_deref()),
        (Some("X"), Some("y"))
    );
    // A board without docs has no rules to ask.
    assert_eq!(
        of(json!({"jira": {"site": "j"}})).jira.unwrap().project,
        None
    );
}

#[test]
fn a_loose_pr_stands_for_itself_when_the_one_below_has_a_ticket() {
    let me = me();
    let all = [pr(1, "PA-1: x"), on(pr(2, "y"), 1), on(pr(3, "z"), 2)].map(Remote::Pr);
    let mut w = World::new(&me, true, &all, NOW);
    w.rules = rules();
    w.rules.pull_requests.ticket_from = vec![TicketFrom::Title];
    assert_eq!(w.root(w.prs[2]).number, 2);
}

#[test]
fn ready_for_approval_is_said_as_each_repo_says_it() {
    let labelled = |mut p: Pr, at: &str| {
        p.labels = vec![Label {
            name: "ready-for-approval".into(),
            at: Some(at.into()),
            by: Some("me".into()),
        }];
        p
    };
    let of = |repo: &str, n, p: Pr| Pr {
        repo: repo.into(),
        number: n,
        head: format!("b{n}"),
        ..p
    };
    let draft = |p: Pr| Pr {
        state: PrState::Draft,
        ..p
    };
    let x = || pr(1, "PA-1: x");
    let late = "2026-12-21T00:00:00.000Z";
    let see = |prs: &[Pr]| {
        let t = Remote::Ticket(ticket("PA-1", Phase::Progress));
        let all: Vec<Remote> = prs.iter().cloned().map(Remote::Pr).chain([t]).collect();
        row(&with_ticket("PA-1"), Local::default(), true, &all)
    };
    // By label, where leaving draft says no more.
    let r = see(&[of("storefront", 1, x())]);
    assert_eq!((r.status, facts(&r)), (Status::Progress, vec![Is::Out]));
    let label = Write::Label(Labelling {
        name: "ready-for-approval".into(),
        on: true,
    });
    assert_eq!(r.prs[0].mark, Some(label));
    let ready = of("storefront", 1, labelled(x(), late));
    let r = see(std::slice::from_ref(&ready));
    assert_eq!((r.status, facts(&r)), (Status::Approval, vec![Is::Ready]));
    // Committed to since: it stays ready, and says so.
    let r = see(&[of(
        "storefront",
        1,
        labelled(x(), "2026-12-18T00:00:00.000Z"),
    )]);
    assert_eq!(
        (r.status, facts(&r)),
        (Status::Approval, vec![Is::Moved, Is::Ready])
    );
    // Until you have reviewed all of its code.
    let (me, p) = (
        me(),
        of("storefront", 1, labelled(x(), "2026-12-18T00:00:00.000Z")),
    );
    let remotes = [Remote::Pr(p.clone())];
    let mut w = World::new(&me, true, &remotes, NOW);
    w.rules = rules();
    for (left, is) in [(1, vec![Is::Moved, Is::Ready]), (0, vec![Is::Ready])] {
        let progress = Progress {
            total: 2,
            left,
            moved: false,
        };
        w.progress.insert(p.id().key(), progress);
        assert_eq!(w.pr_facts(&p), is);
    }
    // One PR that isn't holds the item back, wherever it is.
    assert_eq!(
        see(&[ready.clone(), of("admin", 2, x())]).status,
        Status::Progress
    );
    // By leaving draft.
    let r = see(&[ready.clone(), of("api-gateway", 2, x())]);
    assert_eq!(r.status, Status::Approval);
    let mark = |p: Pr| see(&[p]).prs[0].mark.clone();
    let leave = Some(Write::Draft(false));
    let approved = |p: Pr| Pr {
        review: Review::Approved,
        ..p
    };
    assert_eq!(mark(of("infra", 2, x())), leave);
    assert_eq!(mark(of("infra", 2, draft(x()))), leave);
    assert_eq!(mark(of("infra", 2, draft(approved(x())))), leave);
    // Through, a label on a draft, or no approval needed.
    assert_eq!(mark(of("infra", 2, approved(x()))), None);
    assert_eq!(mark(of("admin", 2, draft(x()))), None);
    assert_eq!(mark(of("internal-documentation", 2, x())), None);
    assert_eq!(
        see(&[ready.clone(), of("infra", 2, draft(x()))]).status,
        Status::Progress
    );
    // Not at all.
    let kb = |p| of("internal-documentation", 3, p);
    assert_eq!(see(&[ready, kb(draft(x()))]).status, Status::Approval);
    assert_eq!(see(&[kb(x())]).status, Status::Progress);
    // A label on a draft waits for it to leave draft.
    assert_eq!(
        see(&[of("admin", 1, draft(labelled(x(), late)))]).status,
        Status::Progress
    );
}

#[test]
fn a_label_on_its_way_shows_at_once() {
    let mut p = pr(1, "PA-1: x");
    p.repo = "admin".into();
    let local = |state| Local {
        ops: vec![Op {
            id: 1,
            item_id: 1,
            target: Some(p.id().key()),
            tries: 0,
            actor: "web".into(),
            at: NOW.into(),
            write: Write::Label(Labelling {
                name: "ready-for-approval".into(),
                on: true,
            }),
            from: None,
            state,
            error: None,
        }],
        ..Default::default()
    };
    let t = Remote::Ticket(ticket("PA-1", Phase::Review));
    let all = [t, Remote::Pr(p.clone())];
    let see = |state| row(&with_ticket("PA-1"), local(state), true, &all).status;
    assert_eq!(see(OpState::Queued), Status::Approval);
    assert_eq!(see(OpState::Failed), Status::Progress);
}

#[test]
fn a_ticket_jira_closed_early_stays_open_with_its_prs() {
    let see = |repo: &str, state| {
        let mut merged = pr(1, "PA-1: x");
        merged.state = PrState::Merged;
        let mut p = pr(2, "PA-1: y");
        (p.repo, p.state) = (repo.into(), state);
        let t = Remote::Ticket(ticket("PA-1", Phase::Done));
        let all = [t, Remote::Pr(merged), Remote::Pr(p)];
        row(&with_ticket("PA-1"), Local::default(), true, &all)
    };
    // Also where it needs no approval: someone still has to merge it.
    for repo in ["storefront", "internal-documentation"] {
        let r = see(repo, PrState::Open);
        assert_eq!((r.status, facts(&r)), (Status::Progress, vec![Is::Out]));
    }
    assert!(see("storefront", PrState::Merged).over());
}
