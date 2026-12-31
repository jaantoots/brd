use super::*;

fn store() -> Store {
    let mut s = Store::open_in_memory("web").unwrap();
    for slug in ["local", "synced"] {
        s.create_board(NewBoard {
            slug: slug.into(),
            name: None,
        })
        .unwrap();
    }
    s.set_sources("synced", sources()).unwrap();
    s
}

fn sources() -> Sources {
    serde_json::from_value(json!({
        "docs": {"root": "/r"},
        "jira": {"site": "j.example", "project": "PA", "jql": "x"},
        "github": {"org": "o", "repos": ["r"]},
    }))
    .unwrap()
}

fn add(s: &mut Store, title: &str, links: &[&str]) -> Item {
    s.create_item(
        "local",
        NewItem {
            title: title.into(),
            brief: None,
            links: links.iter().map(|l| l.to_string()).collect(),
        },
    )
    .unwrap()
}

fn close(s: &mut Store, id: i64, outcome: Outcome, to: Option<&str>) -> Result<Item> {
    s.patch_item(
        id,
        ItemPatch {
            closed: Some(Some(Closed {
                outcome,
                to: to.map(Into::into),
                at: None,
            })),
            ..Default::default()
        },
    )
}

fn ticket(key: &str, phase: Phase) -> Ticket {
    Ticket {
        key: key.into(),
        url: format!("https://j.example/browse/{key}"),
        title: format!("{key} title"),
        phase,
        status: phase.name().into(),
        issue_type: "task".into(),
        priority: Some(Priority::Medium),
        assignee: None,
        parent: None,
        labels: vec![],
        description: "old words".into(),
        comments: vec![],
        updated_at: now(),
    }
}

fn doc(name: &str, key: Option<&str>) -> Doc {
    Doc {
        root: "/r".into(),
        path: format!("backlog/{name}.md"),
        name: name.into(),
        stage: "backlog".into(),
        title: format!("{name} doc"),
        ticket: key.map(Into::into),
        priority: None,
        lede: "Lede.".into(),
        status: String::new(),
        next: String::new(),
        body: "Lede.".into(),
        prs: vec![],
        url: None,
        permalink: Some("https://h/blob/c1/feature/x.md".into()),
    }
}

pub fn pr(number: u64, title: &str) -> Pr {
    Pr {
        owner: "o".into(),
        repo: "r".into(),
        number,
        url: format!("https://github.com/o/r/pull/{number}"),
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
        written_at: now(),
        updated_at: now(),
    }
}

fn tracks(docs: Vec<Doc>) -> Tracks {
    let text = docs::tests::EXAMPLE.to_string();
    let rules = docs::rules(&text).unwrap();
    Tracks { text, rules, docs }
}

fn sync(s: &mut Store, docs: Vec<Doc>, tickets: Vec<Ticket>, prs: Vec<Pr>) {
    let b = s.board("synced").unwrap();
    s.apply(
        &b,
        Fetched {
            docs: Some(("/r".into(), tracks(docs))),
            tickets: Some(tickets),
            referred: prs.into_iter().map(Remote::Pr).collect(),
            me: Me {
                jira: None,
                github: Some("me".into()),
            },
            ..Default::default()
        },
    )
    .unwrap();
}

fn names(s: &Store) -> Vec<String> {
    let mut v: Vec<String> = (s.view("synced", true).unwrap().rows.iter())
        .map(|r| format!("{} {}", r.name(), r.title))
        .collect();
    v.sort();
    v
}

#[test]
fn append_only_enforced() {
    let mut s = store();
    let i = add(&mut s, "x", &[]);
    s.add_occurrence(i.id, Occurrence::default()).unwrap();
    for sql in [
        "UPDATE item_revs SET title = 'y'",
        "DELETE FROM item_revs",
        "UPDATE txns SET actor = 'z'",
        "UPDATE board_revs SET name = 'n'",
        "DELETE FROM items",
        "UPDATE entries SET body = '{}'",
        "DELETE FROM entries",
    ] {
        let err = s.conn.execute(sql, []).unwrap_err().to_string();
        assert!(err.contains("append-only"), "{sql}: {err}");
    }
}

#[test]
fn edits_make_revisions_and_no_op_edits_make_nothing() {
    let mut s = store();
    let i = add(&mut s, " first\n one ", &[]);
    assert_eq!(i.title, "first one");
    let rename = |base_rev| ItemPatch {
        base_rev,
        title: Some("second".into()),
        ..Default::default()
    };
    let i = s.patch_item(i.id, rename(Some(1))).unwrap();
    assert_eq!(i.rev, 2);
    let before = s.pulse().unwrap();
    assert_eq!(s.patch_item(i.id, rename(None)).unwrap().rev, 2);
    assert_eq!(s.pulse().unwrap(), before);
    let stale = s.patch_item(
        i.id,
        ItemPatch {
            title: Some("third".into()),
            ..rename(Some(1))
        },
    );
    assert!(matches!(stale, Err(Error::Conflict(_))));
    let h = s.detail(i.id).unwrap().activity;
    assert_eq!(
        (&h[0].changes[0].from, &h[0].changes[0].to),
        (&json!("first one"), &json!("second"))
    );
}

#[test]
fn a_brief_stays_brief() {
    let mut s = store();
    let i = add(&mut s, "x", &[]);
    let set = |s: &mut Store, n: usize| {
        s.patch_item(
            i.id,
            ItemPatch {
                brief: Some("a".repeat(n)),
                ..Default::default()
            },
        )
    };
    assert!(set(&mut s, BRIEF_MAX).is_ok());
    assert!(matches!(
        set(&mut s, BRIEF_MAX + 1),
        Err(Error::BadRequest(_))
    ));
    // One from before the limit can be cut down in steps, not grown.
    assert!(check_brief(&"a".repeat(500), &"a".repeat(600)).is_ok());
    assert!(check_brief(&"a".repeat(601), &"a".repeat(600)).is_err());
}

#[test]
fn a_close_says_where_the_work_went() {
    let mut s = store();
    let i = add(&mut s, "x", &[]);
    assert!(close(&mut s, i.id, Outcome::Recorded, None).is_err());
    assert!(close(&mut s, i.id, Outcome::HandedOff, None).is_err());
    s.add_link(i.id, "https://j.example/browse/PA-1", None)
        .unwrap();
    s.claim(i.id, "s", "wt", false).unwrap();
    let i = close(&mut s, i.id, Outcome::Recorded, None).unwrap();
    assert!(i.closed.unwrap().at.is_some());
    assert!(s.row(i.id).unwrap().claim.is_none());
}

#[test]
fn a_closed_item_leaves_the_list_whoever_closed_it() {
    let mut s = store();
    let (a, b) = (add(&mut s, "a", &[]).id, add(&mut s, "b", &[]).id);
    close(&mut s, a, Outcome::NoAction, None).unwrap();
    s.actor = "claude".into();
    close(&mut s, b, Outcome::NoAction, None).unwrap();
    assert!(s.view("local", false).unwrap().rows.is_empty());
    assert_eq!(s.view("local", true).unwrap().rows.len(), 2);
}

#[test]
fn one_live_claim_per_item() {
    let mut s = store();
    let id = add(&mut s, "x", &[]).id;
    s.claim(id, "one", "a", false).unwrap();
    assert!(s.claim(id, "one", "a", false).is_ok());
    assert!(matches!(
        s.claim(id, "two", "b", false),
        Err(Error::Conflict(_))
    ));
    s.conn
        .execute("UPDATE claims SET beat = ?1", [ago(CLAIM_MINUTES * 60 + 1)])
        .unwrap();
    assert!(s.row(id).unwrap().claim.unwrap().stale);
    s.claim(id, "two", "b", false).unwrap();
    assert_eq!(s.claim(id, "one", "a", true).unwrap().session, "one");
    s.beat("one").unwrap();
    assert_eq!(s.session_claims("one").unwrap(), [id]);
}

#[test]
fn an_ask_is_answered_once_by_number_or_words() {
    let mut s = store();
    let id = add(&mut s, "x", &[]).id;
    let new = |default: &str| NewAsk {
        question: "Which?".into(),
        options: vec!["Keep".into(), "Drop".into()],
        default: Some(default.into()),
    };
    // The answer goes to the session on the item, so no other one asks.
    assert!(matches!(
        s.ask(id, "one", new("2")),
        Err(Error::Conflict(_))
    ));
    s.claim(id, "one", "w", false).unwrap();
    assert!(matches!(
        s.ask(id, "two", new("2")),
        Err(Error::Conflict(_))
    ));
    let a = s.ask(id, "one", new("2")).unwrap();
    assert_eq!(a.default.as_deref(), Some("Drop"));
    assert!(s.row(id).unwrap().is(Is::Question));
    assert_eq!(s.answer(a.id, "1").unwrap().answer.as_deref(), Some("Keep"));
    assert!(matches!(s.answer(a.id, "2"), Err(Error::Conflict(_))));
    let b = s.ask(id, "one", new("keep")).unwrap();
    assert_eq!(
        s.answer(b.id, "Neither: 3").unwrap().answer.as_deref(),
        Some("Neither: 3")
    );
    assert!(!s.row(id).unwrap().is(Is::Question));
}

#[test]
fn docs_tickets_and_prs_join_into_items() {
    let mut s = store();
    let mut stacked = pr(2, "more of it");
    (stacked.base, stacked.on_default) = ("b1".into(), false);
    let mut other = pr(5, "elsewhere");
    other.repo = "unlisted".into();
    let mut theirs = pr(6, "not mine");
    theirs.author = "ana".into();
    sync(
        &mut s,
        vec![doc("a", Some("PA-1")), doc("idea", None)],
        vec![ticket("PA-1", Phase::Todo), ticket("PA-2", Phase::Todo)],
        vec![
            pr(1, "PA-1: do it"),
            pr(3, "no ticket"),
            pr(4, "PA-99: off board"),
            stacked,
            other,
            theirs,
        ],
    );
    assert_eq!(
        names(&s),
        [
            "PA-1 a doc",
            "PA-2 PA-2 title",
            "idea idea doc",
            "r#3 no ticket"
        ]
    );
    let first = s.find(None, "PA-1").unwrap();
    let row = s.row(first[0]).unwrap();
    assert_eq!(
        row.prs.iter().map(|p| p.pr.number).collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(s.find(None, "b2").unwrap(), first);
    assert_eq!(s.find(None, "r#2").unwrap(), first);
    assert_eq!(s.find(None, "backlog/a.md").unwrap(), first);

    // The same again changes nothing.
    let txns = |s: &Store| {
        s.conn
            .query_row("SELECT MAX(id) FROM txns", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    let before = txns(&s);
    let docs = || vec![doc("a", Some("PA-1")), doc("idea", None)];
    let tickets = || vec![ticket("PA-1", Phase::Todo), ticket("PA-2", Phase::Todo)];
    sync(&mut s, docs(), tickets(), vec![]);
    assert_eq!((txns(&s), names(&s).len()), (before, 4));

    // A doc that gets a key becomes one item with that ticket; one that goes takes its item with it.
    sync(&mut s, vec![doc("idea", Some("PA-2"))], tickets(), vec![]);
    assert_eq!(
        names(&s),
        ["PA-1 PA-1 title", "PA-2 idea doc", "r#3 no ticket"]
    );
    sync(&mut s, vec![doc("other", None)], tickets(), vec![]);
    sync(&mut s, vec![], tickets(), vec![]);
    let open = s.view("synced", false).unwrap().rows;
    assert!(open.iter().all(|r| r.title != "other"), "{open:?}");
}

#[test]
fn joining_keeps_what_was_said_on_both() {
    let mut s = store();
    sync(
        &mut s,
        vec![doc("a", None)],
        vec![ticket("PA-1", Phase::Todo)],
        vec![],
    );
    let idea = s.find(None, "a").unwrap()[0];
    let ticket_item = s.find(None, "PA-1").unwrap()[0];
    for id in [idea, ticket_item] {
        s.claim(id, "one", "w", false).unwrap();
        s.ask(
            id,
            "one",
            NewAsk {
                question: "?".into(),
                ..Default::default()
            },
        )
        .unwrap();
    }
    sync(
        &mut s,
        vec![doc("a", Some("PA-1"))],
        vec![ticket("PA-1", Phase::Todo)],
        vec![],
    );
    assert_eq!(s.find(None, "PA-1").unwrap(), [ticket_item]);
    assert_eq!(names(&s).len(), 1);
    let asks = s.row(ticket_item).unwrap().asks;
    assert_eq!(asks.len(), 2);
    s.claim(ticket_item, "one", "w", false).unwrap();
    for a in asks {
        s.answer(a.id, "yes").unwrap();
    }
    assert_eq!(lines(&s, "one").len(), 2);
    assert!(!s.row(ticket_item).unwrap().is(Is::Question));
}

#[test]
fn a_write_keeps_its_ticket_when_the_doc_changes_its() {
    let mut s = store();
    let tickets = || vec![ticket("PA-1", Phase::Todo), ticket("PA-2", Phase::Todo)];
    sync(&mut s, vec![doc("a", Some("PA-1"))], tickets(), vec![]);
    let id = s.find(None, "a").unwrap()[0];
    s.enqueue(id, Write::Comment("hi".into())).unwrap();
    sync(&mut s, vec![doc("a", Some("PA-2"))], tickets(), vec![]);
    assert_eq!(
        s.next_op().unwrap().unwrap().target.as_deref(),
        Some("PA-1")
    );
    // A doc that no longer names a ticket lets go of it, and the ticket is an item again.
    sync(&mut s, vec![doc("a", None)], tickets(), vec![]);
    assert_eq!(names(&s).len(), 3);
}

#[test]
fn a_pr_given_a_ticket_and_a_deleted_ticket_leave_no_rows_behind() {
    let mut s = store();
    sync(
        &mut s,
        vec![],
        vec![ticket("PA-1", Phase::Todo)],
        vec![pr(1, "loose")],
    );
    assert_eq!(names(&s).len(), 2);
    sync(
        &mut s,
        vec![],
        vec![ticket("PA-1", Phase::Todo)],
        vec![pr(1, "PA-1: loose")],
    );
    assert_eq!(names(&s), ["PA-1 PA-1 title"]);
    let b = s.board("synced").unwrap();
    s.apply(
        &b,
        Fetched {
            missing: vec!["PA-1".into()],
            states: vec![("jira".into(), None)],
            ..Default::default()
        },
    )
    .unwrap();
    assert!(s.view("synced", false).unwrap().rows.is_empty());
}

#[test]
fn a_source_that_failed_changes_nothing() {
    let mut s = store();
    sync(
        &mut s,
        vec![doc("a", None)],
        vec![ticket("PA-1", Phase::Todo)],
        vec![],
    );
    let b = s.board("synced").unwrap();
    let f = Fetched {
        states: vec![
            ("jira".into(), Some("down".into())),
            ("docs".into(), Some("gone".into())),
        ],
        ..Default::default()
    };
    s.apply(&b, f).unwrap();
    assert_eq!(names(&s).len(), 2);
    let v = s.view("synced", false).unwrap();
    assert_eq!(v.sync[1].error.as_deref(), Some("down"));
}

#[test]
fn changes_at_a_source_are_logged_and_brds_own_are_not() {
    let mut s = store();
    sync(&mut s, vec![], vec![ticket("PA-1", Phase::Todo)], vec![]);
    let id = s.find(None, "PA-1").unwrap()[0];
    let logged = |s: &Store| -> i64 {
        let sql = "SELECT COUNT(*) FROM remote_revs";
        s.conn.query_row(sql, [], |r| r.get(0)).unwrap()
    };
    s.enqueue(id, Write::Status(Phase::Progress))
        .unwrap()
        .unwrap();
    assert_eq!(s.row(id).unwrap().phase, Some(Phase::Progress));
    let op = s.next_op().unwrap().unwrap();
    s.finish_op(&op, Ok(OpDone::Wrote(ticket("PA-1", Phase::Progress))))
        .unwrap();
    assert_eq!(logged(&s), 0);
    // Jira's search still has it from before the write, which wins and isn't news.
    let mut stale = ticket("PA-1", Phase::Todo);
    stale.updated_at = ago(60);
    sync(&mut s, vec![], vec![stale], vec![]);
    assert_eq!(s.row(id).unwrap().phase, Some(Phase::Progress));
    assert_eq!(logged(&s), 0);
    let mut t = ticket("PA-1", Phase::Progress);
    t.priority = Some(Priority::High);
    sync(&mut s, vec![], vec![t], vec![]);
    let d = s.detail(id).unwrap();
    assert_eq!(logged(&s), 1);
    assert_eq!(
        (
            d.activity[0].on.as_str(),
            d.activity[0].changes[0].field.as_str()
        ),
        ("PA-1", "priority")
    );
}

#[test]
fn writes_queue_replace_and_undo() {
    let mut s = store();
    sync(&mut s, vec![], vec![ticket("PA-1", Phase::Todo)], vec![]);
    let id = s.find(None, "PA-1").unwrap()[0];
    assert!(s.enqueue(id, Write::Status(Phase::Todo)).unwrap().is_none());
    s.enqueue(id, Write::Status(Phase::Progress)).unwrap();
    let op = s
        .enqueue(id, Write::Status(Phase::Review))
        .unwrap()
        .unwrap();
    assert_eq!(s.row(id).unwrap().ops, std::slice::from_ref(&op));
    assert_eq!(op.from, Some(Write::Status(Phase::Todo)));
    let sent = s.next_op().unwrap().unwrap();
    assert_eq!(sent.id, op.id);
    // What is on its way is what the next one starts from.
    let next = s.enqueue(id, Write::Status(Phase::Done)).unwrap().unwrap();
    assert_eq!(next.from, Some(Write::Status(Phase::Review)));
    s.finish_op(&sent, Ok(OpDone::Wrote(ticket("PA-1", Phase::Review))))
        .unwrap();
    assert!(s.undo_op(next.id).unwrap().is_none());
    let back = s.undo_op(sent.id).unwrap().unwrap();
    assert_eq!(back.write, Write::Status(Phase::Todo));

    let b = s.next_op().unwrap().unwrap();
    s.finish_op(&b, Err("no".into())).unwrap();
    assert!(s.row(id).unwrap().is(Is::Refused));
    assert_eq!(s.retry_op(b.id).unwrap().state, OpState::Queued);
    s.drop_op(b.id).unwrap();
    assert!(s.row(id).unwrap().ops.is_empty());
}

#[test]
fn a_created_ticket_joins_or_is_linked() {
    let mut s = store();
    sync(&mut s, vec![doc("a", None)], vec![], vec![]);
    let new = || {
        Write::Create(NewTicket {
            title: "t".into(),
            issue_type: "Task".into(),
            priority: None,
            parent: None,
            description: "old words".into(),
        })
    };
    let idea = s.find(None, "a").unwrap()[0];
    let local = add(&mut s, "x", &[]).id;
    for id in [idea, local] {
        s.enqueue(id, new()).unwrap();
        assert!(s.enqueue(id, new()).is_err());
        let op = s.next_op().unwrap().unwrap();
        s.finish_op(
            &op,
            Ok(OpDone::Created(ticket(&format!("PA-{id}"), Phase::Todo))),
        )
        .unwrap();
    }
    assert_eq!(s.item(idea).unwrap().ticket, Some(format!("PA-{idea}")));
    // brd wrote that description, so a later push replaces nobody's words.
    assert!(!s.detail(idea).unwrap().projection.unwrap().edited);
    assert_eq!(
        s.item(local).unwrap().links[0].short_text(),
        format!("PA-{local}")
    );
}

#[test]
fn links_add_dedupe_remove() {
    let mut s = store();
    let id = add(&mut s, "x", &["https://github.com/o/r/pull/1"]).id;
    assert!(matches!(
        s.add_link(id, "o/r#1", None),
        Err(Error::Conflict(_))
    ));
    let l = s.item(id).unwrap().links[0].id;
    s.remove_link(l).unwrap();
    assert!(s.item(id).unwrap().links.is_empty());
    s.add_link(id, "o/r#1", None).unwrap();
}

/// A v3 database as the last kanban version left it.
#[test]
fn columns_become_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("brd.db");
    let c = Connection::open(&path).unwrap();
    for sql in [
        include_str!("schema.sql"),
        include_str!("schema_v2.sql"),
        include_str!("schema_v3.sql"),
    ] {
        c.execute_batch(sql).unwrap();
    }
    c.execute_batch(
        r#"PRAGMA user_version = 3;
        INSERT INTO txns (at, actor) VALUES ('2026-12-01T00:00:00.000Z', 'claude');
        INSERT INTO boards DEFAULT VALUES;
        INSERT INTO board_revs VALUES (1, 1, 1, 'b', 'B',
          '[{"key":"open","name":"Open"},{"key":"waiting","name":"W"},{"key":"done","name":"D"},{"key":"old","name":"O","hidden":true}]', 0);
        INSERT INTO items (board_id) VALUES (1), (1), (1), (1);
        INSERT INTO item_revs (item_id, rev, txn_id, title, description, status, note, rank) VALUES
          (1, 1, 1, 'a', 'long', 'open', 'working on it', 1),
          (2, 1, 1, 'b', '', 'waiting', 'Ana to confirm; then close', 1),
          (3, 1, 1, 'c', '', 'done', 'Fixed by #12', 1),
          (4, 1, 1, 'd', '', 'old', 'No action: self-healed', 1);"#,
    )
    .unwrap();
    drop(c);
    let s = Store::open(&path, "web").unwrap();
    assert!(dir.path().join("brd.v3-backup.db").exists());
    let rows = s.view("b", true).unwrap().rows;
    let is = |id: i64| {
        let r = rows.iter().find(|r| r.id == id).unwrap();
        (r.status, r.is(Is::Waiting), r.over())
    };
    assert_eq!(
        [1, 2, 3, 4].map(is),
        [
            (Status::Open, false, false),
            (Status::Open, true, false),
            (Status::Closed, false, true),
            (Status::Closed, false, true)
        ]
    );
    assert_eq!(s.item(1).unwrap().brief, "long");
    assert_eq!(s.item(1).unwrap().updated_at, "2026-12-01T00:00:00.000Z");
    assert_eq!(
        s.item(2).unwrap().waiting.unwrap().on.as_deref(),
        Some("Ana to confirm")
    );
    let c = s.item(3).unwrap().closed.unwrap();
    assert_eq!(
        (c.outcome, c.at.as_deref()),
        (Outcome::Fixed, Some("2026-12-01T00:00:00.000Z"))
    );
    // The note is still in the history.
    let notes: Vec<_> = (s.detail(1).unwrap().activity.into_iter())
        .flat_map(|a| a.changes)
        .filter(|c| c.field == "note")
        .collect();
    assert_eq!((notes.len(), &notes[0].to), (1, &json!("working on it")));
    // Opening again migrates nothing.
    let rev = s.item(1).unwrap().rev;
    drop(s);
    assert_eq!(Store::open(&path, "web").unwrap().item(1).unwrap().rev, rev);
}

#[test]
fn notes_say_how_an_item_ended() {
    for (note, ticket, want) in [
        (
            "Recorded as PA-1 for the team; self-healed by the repair.",
            true,
            Outcome::Recorded,
        ),
        (
            "No action: self-healed; nothing lost.",
            true,
            Outcome::NoAction,
        ),
        (
            "Fixed by PA-1 (#1090), deployed 15 Dec.",
            true,
            Outcome::Fixed,
        ),
        (
            "Redirected to #support_platform; not ours.",
            false,
            Outcome::HandedOff,
        ),
        ("Won't do", false, Outcome::WontDo),
        (
            "Supported via the template; requester told.",
            false,
            Outcome::Answered,
        ),
    ] {
        assert_eq!(outcome_of_note(note, ticket), want, "{note}");
    }
}

#[test]
fn an_expired_wait_is_told_and_a_silent_agent_goes_stale() {
    let mut s = store();
    let (a, b) = (add(&mut s, "a", &[]).id, add(&mut s, "b", &[]).id);
    let waiting = Some(Some(Waiting {
        on: Some("Ana".into()),
        until: Some("2020-01-01".into()),
    }));
    s.patch_item(
        a,
        ItemPatch {
            waiting,
            ..Default::default()
        },
    )
    .unwrap();
    s.claim(b, "s", "wt", false).unwrap();
    assert!(s.row(a).unwrap().is(Is::Due));
    let stale = |s: &Store| s.row(b).unwrap().claim.unwrap().stale;
    assert!(!stale(&s));
    let beat = ago(CLAIM_MINUTES * 60 + 60);
    s.conn
        .execute("UPDATE claims SET beat = ?1", [beat])
        .unwrap();
    assert!(stale(&s));
}

#[test]
fn joining_carries_holds_and_links() {
    let mut s = store();
    sync(
        &mut s,
        vec![doc("a", None)],
        vec![ticket("PA-1", Phase::Todo)],
        vec![],
    );
    let idea = s.find(None, "a").unwrap()[0];
    s.add_link(idea, "https://x.example/thread", None).unwrap();
    let waiting = Some(Some(Waiting {
        on: Some("Ana".into()),
        until: None,
    }));
    s.patch_item(
        idea,
        ItemPatch {
            waiting,
            ..Default::default()
        },
    )
    .unwrap();
    sync(
        &mut s,
        vec![doc("a", Some("PA-1"))],
        vec![ticket("PA-1", Phase::Todo)],
        vec![],
    );
    let r = s.row(s.find(None, "PA-1").unwrap()[0]).unwrap();
    assert_eq!(
        (r.links.len(), r.waiting.unwrap().on.as_deref()),
        (1, Some("Ana"))
    );
}

#[test]
fn two_docs_that_name_one_ticket_both_show() {
    let mut s = store();
    let t = || vec![ticket("PA-1", Phase::Todo)];
    sync(&mut s, vec![doc("b", Some("PA-1"))], t(), vec![]);
    let owner = s.find(None, "PA-1").unwrap();
    for _ in 0..2 {
        sync(
            &mut s,
            vec![doc("a", Some("PA-1")), doc("b", Some("PA-1"))],
            t(),
            vec![],
        );
        assert_eq!(s.find(None, "PA-1").unwrap(), owner);
        assert_eq!(s.find(None, "b").unwrap(), owner);
        let other = s.row(s.find(None, "a").unwrap()[0]).unwrap();
        assert_eq!(
            (other.drift[0].field.as_str(), other.drift[0].have.as_str()),
            ("ticket", "PA-1")
        );
    }
}

#[test]
fn a_ticket_jira_hasnt_been_asked_about_is_not_gone() {
    let mut s = store();
    sync(&mut s, vec![doc("a", Some("PA-7"))], vec![], vec![]);
    sync(&mut s, vec![], vec![], vec![]);
    assert_eq!(s.view("synced", false).unwrap().rows.len(), 1);
    let b = s.board("synced").unwrap();
    let read = Fetched {
        states: vec![("jira".into(), None)],
        ..Default::default()
    };
    s.apply(&b, read).unwrap();
    assert!(s.view("synced", false).unwrap().rows.is_empty());
}

#[test]
fn a_conflict_github_is_still_working_out_stands() {
    let mut s = store();
    let mut p = pr(1, "loose");
    p.conflict = true;
    sync(&mut s, vec![], vec![], vec![p.clone()]);
    let id = s.find(None, "r#1").unwrap()[0];
    p.conflict = false;
    let b = s.board("synced").unwrap();
    let f = Fetched {
        unsure: HashSet::from([p.id()]),
        referred: vec![Remote::Pr(p)],
        ..Default::default()
    };
    s.apply(&b, f).unwrap();
    let r = s.row(id).unwrap();
    assert!(r.is(Is::Conflict));
}

#[test]
fn a_pr_that_waits_on_your_review_is_an_item() {
    let mut s = store();
    let mut p = pr(1, "theirs");
    (p.author, p.requested) = ("ana".into(), vec!["me".into()]);
    sync(&mut s, vec![], vec![], vec![p]);
    let rows = s.view("synced", false).unwrap().rows;
    assert!(rows[0].is(Is::ReviewAsked));
}

#[test]
fn a_new_ticket_a_sync_saw_first_is_one_item() {
    let mut s = store();
    sync(&mut s, vec![doc("a", None)], vec![], vec![]);
    let idea = s.find(None, "a").unwrap()[0];
    crate::server::new_ticket(&mut s, idea, None).unwrap();
    let op = s.next_op().unwrap().unwrap();
    sync(
        &mut s,
        vec![doc("a", None)],
        vec![ticket("PA-5", Phase::Todo)],
        vec![],
    );
    s.finish_op(&op, Ok(OpDone::Created(ticket("PA-5", Phase::Todo))))
        .unwrap();
    assert_eq!(s.find(None, "PA-5").unwrap(), [idea]);
    assert_eq!(names(&s).len(), 1);
}

#[test]
fn your_close_settles_older_news_and_opening_it_again_undoes_that() {
    let mut s = store();
    let id = add(&mut s, "x", &[]).id;
    s.actor = "claude".into();
    s.add_occurrence(id, Occurrence::default()).unwrap();
    s.actor = "web".into();
    close(&mut s, id, Outcome::NoAction, None).unwrap();
    assert!(s.row(id).unwrap().over());
    let open = ItemPatch {
        closed: Some(None),
        ..Default::default()
    };
    s.patch_item(id, open).unwrap();
    let r = s.row(id).unwrap();
    assert_eq!(r.status, Status::Open);
}

#[test]
fn docs_that_swap_tickets_keep_their_items() {
    let mut s = store();
    let t = || vec![ticket("PA-1", Phase::Todo), ticket("PA-2", Phase::Todo)];
    sync(
        &mut s,
        vec![doc("a", Some("PA-1")), doc("b", Some("PA-2"))],
        t(),
        vec![],
    );
    let of = |s: &Store, r: &str| s.find(None, r).unwrap();
    let (a, b) = (of(&s, "a"), of(&s, "b"));
    sync(
        &mut s,
        vec![doc("a", Some("PA-2")), doc("b", Some("PA-1"))],
        t(),
        vec![],
    );
    assert_eq!(
        (of(&s, "a"), of(&s, "b"), names(&s).len()),
        (a.clone(), b.clone(), 2)
    );
    assert_eq!((of(&s, "PA-2"), of(&s, "PA-1")), (a, b));
}

#[test]
fn a_claim_moves_with_its_item() {
    let mut s = store();
    sync(
        &mut s,
        vec![doc("a", None)],
        vec![ticket("PA-1", Phase::Todo)],
        vec![],
    );
    let idea = s.find(None, "a").unwrap()[0];
    s.claim(idea, "one", "wt", false).unwrap();
    sync(
        &mut s,
        vec![doc("a", Some("PA-1"))],
        vec![ticket("PA-1", Phase::Todo)],
        vec![],
    );
    let kept = s.find(None, "PA-1").unwrap()[0];
    assert!(matches!(
        s.claim(kept, "two", "wt", false),
        Err(Error::Conflict(_))
    ));
    // By either id, it is the same item.
    s.release(idea).unwrap();
    assert!(s.row(kept).unwrap().claim.is_none());
}

#[test]
fn an_undo_is_for_the_ticket_it_wrote() {
    let mut s = store();
    let t = || vec![ticket("PA-1", Phase::Todo), ticket("PA-2", Phase::Todo)];
    sync(&mut s, vec![doc("a", Some("PA-1"))], t(), vec![]);
    let id = s.find(None, "a").unwrap()[0];
    s.enqueue(id, Write::Status(Phase::Progress)).unwrap();
    let op = s.next_op().unwrap().unwrap();
    sync(&mut s, vec![doc("a", Some("PA-2"))], t(), vec![]);
    // What is on its way to the old ticket doesn't show on the new one.
    assert_eq!(s.row(id).unwrap().phase, Some(Phase::Todo));
    s.finish_op(&op, Ok(OpDone::Wrote(ticket("PA-1", Phase::Progress))))
        .unwrap();
    assert!(matches!(s.undo_op(op.id), Err(Error::Conflict(_))));
}

#[test]
fn rules_this_version_refuses_dont_shut_the_board() {
    let mut s = store();
    sync(&mut s, vec![doc("a", None)], vec![], vec![]);
    s.conn.execute("UPDATE rules SET text = 'old'", []).unwrap();
    assert_eq!(s.view("synced", false).unwrap().rows.len(), 1);
}

#[test]
fn a_label_isnt_undone_by_a_read_from_before_it() {
    let mut s = store();
    let old = pr(1, "loose");
    sync(&mut s, vec![], vec![], vec![old.clone()]);
    let id = s.find(None, "r#1").unwrap()[0];
    let key = old.id().key();
    let l = |name: &str| {
        Write::Label(Labelling {
            name: name.into(),
            on: true,
        })
    };
    let op = s.enqueue_on_pr(id, &key, l("ready")).unwrap().unwrap();
    // Another label's write is its own.
    let other = s.enqueue_on_pr(id, &key, l("other")).unwrap().unwrap();
    assert_eq!(s.op(op.id).unwrap().state, OpState::Queued);
    s.drop_op(other.id).unwrap();
    let mut new = old.clone();
    op.write.apply_to_pr(&mut new, &op);
    new.updated_at = "2999-01-01T00:00:00.000Z".into();
    s.finish_op(&op, Ok(OpDone::OnPr(new, true))).unwrap();
    let b = s.board("synced").unwrap();
    let unsure = Fetched {
        unsure: HashSet::from([old.id()]),
        referred: vec![Remote::Pr(old.clone())],
        ..Default::default()
    };
    s.apply(&b, unsure).unwrap();
    sync(&mut s, vec![], vec![], vec![old]);
    assert!(s.pr(&key).unwrap().unwrap().label("ready").is_some());
}

#[test]
fn a_board_has_its_own_items_or_its_sources_and_only_its_own_are_numbered() {
    let mut s = store();
    let first = add(&mut s, "one", &[]);
    sync(&mut s, vec![doc("a", None), doc("b", None)], vec![], vec![]);
    let second = add(&mut s, "two", &[]);
    assert_eq!((first.number, second.number), (Some(1), Some(2)));
    assert!(second.id > 2, "docs took ids in between, and no numbers");
    assert_eq!(s.find(None, "#2").unwrap(), [second.id]);
    let new = NewItem {
        title: "x".into(),
        ..Default::default()
    };
    assert!(matches!(
        s.create_item("synced", new),
        Err(Error::BadRequest(_))
    ));

    // Given sources, it keeps what stands for one ticket there, and lets go of the rest.
    let ticketed = add(&mut s, "three", &["https://j.example/browse/PA-7"]);
    close(&mut s, ticketed.id, Outcome::Answered, None).unwrap();
    s.set_sources("local", sources()).unwrap();
    let left = s.rows(&s.board("local").unwrap()).unwrap();
    assert_eq!(left.iter().map(|r| r.id).collect::<Vec<_>>(), [ticketed.id]);
    assert_eq!(left[0].closed, None, "its ticket says whether it is over");
    assert_eq!(s.numbered(2).unwrap(), second.id, "kept in history");
    let restore = ItemPatch {
        deleted: Some(false),
        ..Default::default()
    };
    assert!(s.patch_item(second.id, restore).is_err());
    assert!(close(&mut s, ticketed.id, Outcome::Fixed, None).is_err());
}

#[test]
fn a_pr_that_an_item_of_another_board_links_is_no_item_here() {
    let mut s = store();
    let here = |s: &Store| s.rows(&s.board("synced").unwrap()).unwrap().len();
    let url = |n: u64| pr(n, "").url;
    add(&mut s, "known before", &[&url(1)]);
    let prs = || vec![pr(1, "one"), pr(2, "two")];
    sync(&mut s, vec![], vec![], prs());
    let loose = s.rows(&s.board("synced").unwrap()).unwrap();
    assert_eq!(
        loose.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(),
        ["two"]
    );

    let after = add(&mut s, "linked after", &[&url(2)]);
    sync(&mut s, vec![], vec![], prs());
    assert_eq!(here(&s), 0);
    assert_eq!(
        s.detail(loose[0].id).unwrap().row.id,
        after.id,
        "it leads there"
    );
    sync(&mut s, vec![], vec![], prs());
    assert_eq!(here(&s), 0);
}

#[test]
fn naming_another_outcome_keeps_when_it_closed() {
    let mut s = store();
    let id = add(&mut s, "a", &[]).id;
    let at = Some("2026-12-01T00:00:00.000Z".to_string());
    let closed = Closed {
        outcome: Outcome::Answered,
        to: None,
        at: at.clone(),
    };
    let patch = ItemPatch {
        closed: Some(Some(closed)),
        ..Default::default()
    };
    s.patch_item(id, patch).unwrap();
    let c = close(&mut s, id, Outcome::HandedOff, Some("Ana")).unwrap();
    assert_eq!(c.closed.unwrap().at, at);
}

#[test]
fn a_stack_goes_with_its_bottom_to_the_item_that_links_it() {
    let mut s = store();
    let mut upper = pr(2, "more of it");
    (upper.base, upper.on_default) = ("b1".into(), false);
    let prs = vec![pr(1, "loose"), upper];
    sync(&mut s, vec![], vec![], prs.clone());
    let loose = s.rows(&s.board("synced").unwrap()).unwrap();
    assert_eq!((loose.len(), loose[0].prs.len()), (1, 2));
    // Both link one Jira issue, written differently.
    s.add_link(loose[0].id, "http://j.example/browse/PA-9", None)
        .unwrap();
    let links = [prs[0].url.as_str(), "https://j.example/browse/PA-9"];
    let on_call = add(&mut s, "on call", &links);
    sync(&mut s, vec![], vec![], prs);
    assert!(s.rows(&s.board("synced").unwrap()).unwrap().is_empty());
    assert_eq!(s.row(on_call.id).unwrap().prs.len(), 2);
}

fn hide(s: &mut Store, id: i64, hidden: bool) -> Result<Item> {
    s.patch_item(
        id,
        ItemPatch {
            hidden: Some(hidden),
            ..Default::default()
        },
    )
}

#[test]
fn a_hidden_item_stays_so_until_it_closes() {
    let mut s = store();
    let t = |phase| vec![ticket("PA-1", phase)];
    let with = |state| {
        let mut p = pr(1, "loose");
        p.state = state;
        vec![p]
    };
    sync(&mut s, vec![], t(Phase::Todo), with(PrState::Open));
    let b = s.board("synced").unwrap();
    let ids: Vec<i64> = s.rows(&b).unwrap().iter().map(|r| r.id).collect();
    for id in &ids {
        hide(&mut s, *id, true).unwrap();
    }
    let stand = |s: &Store| -> Vec<(Status, bool)> {
        (ids.iter())
            .map(|id| (s.row(*id).unwrap().status, s.item(*id).unwrap().hidden))
            .collect()
    };
    // Work on it changes nothing.
    sync(&mut s, vec![], t(Phase::Progress), with(PrState::Draft));
    assert_eq!(stand(&s), [(Status::Hidden, true); 2]);
    let sums = s.summaries().unwrap();
    let sum = sums.iter().find(|x| x.board.slug == "synced").unwrap();
    assert_eq!(sum.open, 0);

    sync(&mut s, vec![], t(Phase::Done), with(PrState::Merged));
    assert_eq!(stand(&s), [(Status::Closed, false); 2]);
    assert!(hide(&mut s, ids[0], true).is_err());
    // Opened again, it is back in sight.
    sync(&mut s, vec![], t(Phase::Todo), with(PrState::Open));
    assert!(stand(&s).iter().all(|(st, h)| *st != Status::Hidden && !h));
}

#[test]
fn a_ticket_closed_with_a_pr_still_open_stays_hidden() {
    let mut s = store();
    let done = || vec![ticket("PA-1", Phase::Done)];
    sync(&mut s, vec![], done(), vec![pr(1, "PA-1: x")]);
    let id = s.rows(&s.board("synced").unwrap()).unwrap()[0].id;
    hide(&mut s, id, true).unwrap();
    sync(&mut s, vec![], done(), vec![pr(1, "PA-1: x")]);
    assert_eq!(s.row(id).unwrap().status, Status::Hidden);
}

#[test]
fn what_is_only_missing_stays_hidden() {
    let mut s = store();
    sync(&mut s, vec![doc("a", None)], vec![], vec![]);
    let id = s.rows(&s.board("synced").unwrap()).unwrap()[0].id;
    hide(&mut s, id, true).unwrap();
    // As when the docs repo has another branch checked out.
    sync(&mut s, vec![], vec![], vec![]);
    assert!(s.item(id).unwrap().hidden);
    sync(&mut s, vec![doc("a", None)], vec![], vec![]);
    assert_eq!(s.row(id).unwrap().status, Status::Hidden);
}

#[test]
fn closing_a_local_item_ends_its_hiding_and_undoing_that_brings_it_back() {
    let mut s = store();
    let id = add(&mut s, "a", &[]).id;
    hide(&mut s, id, true).unwrap();
    assert!(!close(&mut s, id, Outcome::Fixed, None).unwrap().hidden);
    let back = ItemPatch {
        closed: Some(None),
        hidden: Some(true),
        ..Default::default()
    };
    s.patch_item(id, back).unwrap();
    assert_eq!(s.row(id).unwrap().status, Status::Hidden);
}

#[test]
fn a_confirmed_close_ends_hiding_before_the_next_sync() {
    let mut s = store();
    sync(&mut s, vec![], vec![ticket("PA-1", Phase::Todo)], vec![]);
    let id = s.rows(&s.board("synced").unwrap()).unwrap()[0].id;
    hide(&mut s, id, true).unwrap();
    s.enqueue(id, Write::Status(Phase::Done)).unwrap();
    assert!(s.item(id).unwrap().hidden, "only asked for");
    let op = s.next_op().unwrap().unwrap();
    s.finish_op(&op, Ok(OpDone::Wrote(ticket("PA-1", Phase::Done))))
        .unwrap();
    assert!(!s.item(id).unwrap().hidden);
}

#[test]
fn a_hidden_doc_stays_hidden_when_it_names_its_ticket() {
    let mut s = store();
    let t = || vec![ticket("PA-1", Phase::Todo)];
    sync(&mut s, vec![doc("a", None)], t(), vec![]);
    let rows = s.rows(&s.board("synced").unwrap()).unwrap();
    let idea = rows.iter().find(|r| r.key.is_none()).unwrap().id;
    hide(&mut s, idea, true).unwrap();
    sync(&mut s, vec![doc("a", Some("PA-1"))], t(), vec![]);
    let rows = s.rows(&s.board("synced").unwrap()).unwrap();
    assert_eq!(
        rows.iter().map(|r| r.status).collect::<Vec<_>>(),
        [Status::Hidden]
    );
}

#[test]
fn a_description_is_pushed_from_a_doc_the_host_has_and_over_no_ones_words() {
    let mut s = store();
    let push = |s: &mut Store, description, force| {
        let id = s.find(None, "PA-1").unwrap()[0];
        crate::server::push(s, id, &PushRequest { description, force })
    };
    let written = |ops: &[Op]| ops.iter().map(|o| o.write.field()).collect::<Vec<_>>();
    let mut d = doc("a", Some("PA-1"));
    d.url = Some("https://h/blob/main/backlog/a.md".into());
    let permalink = d.permalink.take();
    let t = ticket("PA-1", Phase::Todo);
    sync(&mut s, vec![d.clone()], vec![t.clone()], vec![]);
    assert!(push(&mut s, true, true).is_err(), "its links go nowhere");
    d.permalink = permalink;
    sync(&mut s, vec![d], vec![t], vec![]);
    assert!(
        push(&mut s, true, false).is_err(),
        "the words are someone's"
    );
    assert!(!s.has_ops().unwrap());
    assert_eq!(written(&push(&mut s, false, false).unwrap()), ["title"]);
    let ops = push(&mut s, true, true).unwrap();
    assert!(written(&ops).contains(&"description"));
}

#[test]
fn a_review_outlives_a_push() {
    let mut s = store();
    let mut p = pr(7, "PA-1: x");
    p.head_sha = "one".into();
    let id = p.id();
    let mark = |ids: &[&str], on| Marking {
        ids: ids.iter().map(|i| i.to_string()).collect(),
        on,
    };
    let progress = |s: &Store| super::progress(&s.conn).unwrap().remove(&id.key()).unwrap();
    assert!(s.mark_lines(&id, &mark(&["a"], true)).is_err());

    assert_eq!(
        s.opened(&p, &["a", "b", "c"], true).unwrap(),
        (vec![], None)
    );
    s.mark_lines(&id, &mark(&["a", "b", "c"], true)).unwrap();
    s.mark_lines(&id, &mark(&["c"], false)).unwrap();
    let is = progress(&s);
    assert_eq!((is.total, is.left, is.moved), (3, 1, false));

    // Pushed to while you were away: only what is new is left.
    p.head_sha = "two".into();
    s.write(|tx| save_remote(&tx.tx, &Remote::Pr(p.clone()), true))
        .unwrap();
    assert_eq!(s.moved().unwrap(), [(id.clone(), "two".to_string())]);
    s.opened(&p, &["a", "b", "d"], false).unwrap();
    assert_eq!(s.moved().unwrap(), []);
    let is = progress(&s);
    assert_eq!((is.total, is.left, is.moved), (3, 1, true));

    let (marks, before) = s.opened(&p, &["a", "b", "d"], true).unwrap();
    assert_eq!((marks.len(), before.as_deref()), (2, Some("one")));
    assert!(!progress(&s).moved);
    // Opening it again changes nothing, so no page reads anything again.
    let pulse = s.pulse().unwrap();
    s.opened(&p, &["a", "b", "d"], true).unwrap();
    assert_eq!(s.pulse().unwrap(), pulse);
}

#[test]
fn a_pr_read_ahead_isnt_begun() {
    let mut s = store();
    let mut p = pr(7, "x");
    p.head_sha = "one".into();
    s.opened(&p, &["a"], false).unwrap();
    p.head_sha = "two".into();
    s.write(|tx| save_remote(&tx.tx, &Remote::Pr(p.clone()), true))
        .unwrap();
    assert!(super::progress(&s.conn).unwrap().is_empty() && s.moved().unwrap().is_empty());
    s.opened(&p, &["a"], true).unwrap();
    assert_eq!(super::progress(&s.conn).unwrap().len(), 1);
}

fn lines(s: &Store, session: &str) -> Vec<String> {
    let all = s.untold(Some(session)).unwrap();
    all.iter().map(|(_, e)| events::line(e)).collect()
}

#[test]
fn the_session_on_an_item_is_told_what_you_did_once() {
    let mut s = store();
    let id = add(&mut s, "It broke", &[]).id;
    let other = add(&mut s, "Other", &[]).id;
    s.say(id, " look at the logs first\n").unwrap();
    s.say(other, "not for it").unwrap();
    assert!(s.row(id).unwrap().is(Is::Untold));

    // What nobody had goes to the one that claims it.
    s.claim(id, "one", "w", false).unwrap();
    assert_eq!(lines(&s, "one"), ["#1: you said: look at the logs first"]);
    let ids: Vec<i64> = (s.untold(None).unwrap().iter())
        .map(|(_, e)| e.id)
        .collect();
    s.told(&ids, "one").unwrap();
    assert!(lines(&s, "one").is_empty() && !s.row(id).unwrap().is(Is::Untold));

    let ask = |s: &mut Store, id| {
        let a = NewAsk {
            question: "Which?".into(),
            ..Default::default()
        };
        s.ask(id, "one", a).unwrap().id
    };
    let a = ask(&mut s, id);
    s.answer(a, "the first").unwrap();
    assert_eq!(lines(&s, "one"), ["#1: you answered \"Which?\": the first"]);
    // Its asker has left: the answer is for the next one.
    s.untell(other).unwrap();
    s.claim(other, "one", "w", false).unwrap();
    let b = ask(&mut s, other);
    s.release(other).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2));
    s.answer(b, "none").unwrap();
    assert!(s.row(other).unwrap().is(Is::Untold));

    // An agent's words are its own, and what it does isn't told.
    s.actor = "codex".into();
    s.did(id, "marked r#1 ready for approval").unwrap();
    s.say(id, "the schema changed").unwrap();
    assert_eq!(
        lines(&s, "one")[1..],
        ["#1: codex said: the schema changed"]
    );
}

#[test]
fn what_you_said_to_nobody_can_be_dropped_and_goes_when_you_close() {
    let mut s = store();
    let id = add(&mut s, "It broke", &[]).id;
    s.say(id, "never mind").unwrap();
    s.untell(id).unwrap();
    assert!(!s.row(id).unwrap().is(Is::Untold));
    s.say(id, "look again").unwrap();
    assert!(s.row(id).unwrap().is(Is::Untold));
    close(&mut s, id, Outcome::NoAction, None).unwrap();
    assert!(s.row(id).unwrap().over());
    let open = ItemPatch {
        closed: Some(None),
        ..Default::default()
    };
    s.patch_item(id, open).unwrap();
    s.claim(id, "one", "w", false).unwrap();
    assert!(lines(&s, "one").is_empty());
}

#[test]
fn recording_a_recurrence_settles_it_until_it_fires_after_that() {
    let mut s = store();
    let id = add(&mut s, "It broke", &["https://o.sentry.io/issues/A-1"]).id;
    let id_of = |s: &Store| {
        let l = &s.item(id).unwrap().links[0];
        l.reference["id"].as_str().unwrap().to_string()
    };
    let issue = id_of(&s);
    close(&mut s, id, Outcome::NoAction, None).unwrap();
    let fires = |s: &Store, at: String| {
        let sentry = Remote::Sentry(Sentry {
            id: issue.clone(),
            url: "https://s".into(),
            title: "boom".into(),
            status: "unresolved".into(),
            count: 2,
            first_seen: String::new(),
            last_seen: at,
        });
        save_remote(&s.conn, &sentry, true).unwrap();
        s.row(id).unwrap().is(Is::Recurred)
    };
    std::thread::sleep(std::time::Duration::from_millis(2));
    assert!(fires(&s, now()));
    std::thread::sleep(std::time::Duration::from_millis(2));
    // When it was recorded counts, not when it is said to have happened.
    let o = Occurrence {
        at: Some("2026-12-01T00:00:00.000Z".into()),
        ..Default::default()
    };
    s.add_occurrence(id, o).unwrap();
    assert!(s.row(id).unwrap().over());
    assert!(fires(&s, ago(-60)));
}

#[test]
fn the_session_on_an_item_is_told_what_changed_on_github() {
    let mut s = store();
    let t = || vec![ticket("PA-1", Phase::Progress)];
    let (mut a, mut b) = (pr(1, "PA-1: a"), pr(2, "PA-1: b"));
    let read = |s: &mut Store, a: &Pr, b: &Pr| {
        sync(s, vec![], t(), vec![a.clone(), b.clone()]);
    };
    read(&mut s, &a, &b);
    let id = s.find(None, "PA-1").unwrap()[0];

    // Nobody to tell.
    a.threads = 1;
    read(&mut s, &a, &b);
    s.claim(id, "one", "w", false).unwrap();
    assert!(lines(&s, "one").is_empty());

    // A draft is still being worked on.
    b.state = PrState::Draft;
    read(&mut s, &a, &b);
    b.ci = Ci::Fail;
    (a.review, a.threads) = (Review::Approved, 3);
    read(&mut s, &a, &b);
    assert_eq!(
        lines(&s, "one"),
        ["PA-1: on GitHub, r#1 was approved; r#1 has 3 open threads"]
    );
    // It isn't for you to do anything about, and the next session sees for itself.
    assert!(!s.row(id).unwrap().is(Is::Untold));
    s.claim(id, "two", "w", true).unwrap();
    assert!(lines(&s, "two").is_empty());

    a.state = PrState::Merged;
    read(&mut s, &a, &b);
    b.state = PrState::Merged;
    read(&mut s, &a, &b);
    assert_eq!(
        lines(&s, "two"),
        [
            "PA-1: on GitHub, r#1 was merged",
            "PA-1: on GitHub, r#2 was merged; no PR is left open"
        ]
    );
}

#[test]
fn a_cleared_session_goes_on_with_its_claims_and_a_resumed_one_has_its_own() {
    let mut s = store();
    let id = add(&mut s, "It broke", &[]).id;
    s.enter(7, "one", false).unwrap();
    s.claim(id, "one", "w", false).unwrap();
    s.enter(7, "two", true).unwrap();
    assert_eq!(s.session_in(7).unwrap().as_deref(), Some("two"));
    assert_eq!(s.session_claims("two").unwrap(), [id]);
    s.enter(7, "three", false).unwrap();
    assert_eq!(s.session_claims("two").unwrap(), [id]);
}

#[test]
fn a_session_hears_of_a_pr_that_another_board_read_first() {
    let mut s = store();
    let mut p = pr(1, "PA-1: a");
    let id = add(&mut s, "It broke", &[&p.url]).id;
    let read = |s: &mut Store, p: &Pr| {
        let t = vec![ticket("PA-1", Phase::Progress)];
        sync(s, vec![], t, vec![p.clone()]);
    };
    read(&mut s, &p);
    s.claim(id, "one", "w", false).unwrap();
    p.state = PrState::Merged;
    read(&mut s, &p);
    assert_eq!(
        lines(&s, "one"),
        ["#1: on GitHub, r#1 was merged; no PR is left open"]
    );
}

#[test]
fn leaving_draft_is_told_as_ready_where_the_repo_says_it_so() {
    let mut s = store();
    let mut drafts = vec![];
    for (n, repo) in [(1, "infra"), (2, "admin"), (3, "internal-documentation")] {
        let mut p = pr(n, "PA-1: a");
        (p.repo, p.state) = (repo.into(), PrState::Draft);
        drafts.push(p);
    }
    let t = vec![ticket("PA-1", Phase::Progress)];
    sync(&mut s, vec![], t, drafts.clone());
    let id = s.find(None, "PA-1").unwrap()[0];
    s.claim(id, "one", "w", false).unwrap();
    let off = |prs| MarkRequest { prs, on: false };
    let ops = crate::server::draft(&mut s, id, &off(vec![])).unwrap();
    assert_eq!(ops.len(), 3);
    let ready = "PA-1: you marked infra#1 ready for approval";
    let back = "PA-1: you marked infra#1 no longer ready for approval";
    assert_eq!(lines(&s, "one"), [ready]);
    for op in ops {
        s.undo_op(op.id).unwrap();
    }
    assert_eq!(lines(&s, "one"), [ready, back]);

    // Marking it does the same, and the one that waits for a label can't be marked yet.
    let on = |prs| MarkRequest { prs, on: true };
    let ops = crate::server::mark(&mut s, id, &on(vec![])).unwrap();
    let wrote: Vec<_> = ops.iter().map(|o| (&o.target, &o.write)).collect();
    assert_eq!(wrote, [(&Some(drafts[0].id().key()), &Write::Draft(false))]);
    assert_eq!(lines(&s, "one"), [ready, back, ready]);
    let admin = on(vec![drafts[1].id().key()]);
    assert!(crate::server::mark(&mut s, id, &admin).is_err());
}

#[test]
fn an_undone_mark_is_told_only_when_there_was_one_to_undo() {
    let mut s = store();
    let p = pr(1, "PA-1: a");
    let id = add(&mut s, "It broke", &[&p.url]).id;
    let t = vec![ticket("PA-1", Phase::Progress)];
    sync(&mut s, vec![], t, vec![p.clone()]);
    s.claim(id, "one", "w", false).unwrap();
    let mark = |s: &mut Store, ours| {
        let l = Write::Label(Labelling {
            name: "ready".into(),
            on: true,
        });
        s.enqueue_on_pr(id, &p.id().key(), l).unwrap();
        let op = s.next_op().unwrap().unwrap();
        s.finish_op(&op, Ok(OpDone::OnPr(p.clone(), ours))).unwrap();
        s.undo_op(op.id).is_ok()
    };
    // It had the label already.
    assert!(!mark(&mut s, false) && lines(&s, "one").is_empty());
    assert!(mark(&mut s, true));
    let told = ["#1: you marked r#1 no longer ready for approval"];
    assert_eq!(lines(&s, "one"), told);
}

#[test]
fn a_judging_is_followed_and_kept() {
    let mut s = store();
    let mut p = pr(1, "PA-1: x");
    p.head_sha = "a".into();
    sync(
        &mut s,
        vec![],
        vec![ticket("PA-1", Phase::Progress)],
        vec![p.clone()],
    );
    let id = s.find(None, "PA-1").unwrap()[0];
    let state = |s: &Store| s.detail(id).unwrap().judgings[0].state;
    let first = s.start_judging(id, "m").unwrap();
    assert_eq!(s.row(id).unwrap().judged.unwrap().state, Judged::Running);
    assert_eq!(state(&s), Judged::Running);
    assert!(matches!(s.start_judging(id, "m"), Err(Error::Conflict(_))));

    // Pages hear how far it is, and not that it is still there.
    let n = s.pulse().unwrap();
    s.judging_goes_on(first, 3, "Looking.").unwrap();
    assert_eq!(s.pulse().unwrap(), n + 1);
    s.judging_goes_on(first, 3, "Looking.").unwrap();
    assert_eq!(s.pulse().unwrap(), n + 1);

    // One that died makes room for another.
    let long_ago = params![first, ago(JUDGE_DEAD + 1)];
    (s.conn)
        .execute("UPDATE judgings SET beat = ?2 WHERE id = ?1", long_ago)
        .unwrap();
    assert_eq!(state(&s), Judged::Failed);
    let second = s.start_judging(id, "m").unwrap();
    let tokens = Tokens {
        input: 2_000_000,
        cached: 1_900_000,
        output: 5_000,
    };
    let j = Judgement {
        verdict: Ok((false, "**Verdict:** Not ready.".into())),
        prs: vec![(p.id(), "a".into())],
        steps: 9,
        tokens: Some(tokens),
        cost: Some(1.76),
    };
    // The session on it hears of a verdict, unless it asked for it.
    s.claim(id, "one", "here", false).unwrap();
    s.judged(second, &j, Some("one")).unwrap();
    assert!(s.untold(Some("one")).unwrap().is_empty());
    s.judged(second, &j, None).unwrap();
    let told = s.untold(Some("one")).unwrap();
    assert_eq!(
        told.iter()
            .map(|(_, e)| events::line(e))
            .collect::<Vec<_>>(),
        ["PA-1: the reviewer judged it not ready: see `brd show`"]
    );
    let ids: Vec<i64> = told.iter().map(|(_, e)| e.id).collect();
    s.told(&ids, "one").unwrap();
    let old = Judgement {
        verdict: Ok((true, "**Verdict:** Ready.".into())),
        prs: vec![(p.id(), "before".into())],
        ..j
    };
    s.judged(first, &old, None).unwrap();
    let told = s.untold(Some("one")).unwrap();
    assert_eq!(told[0].1.text, "judged it ready; its PRs have moved since");
    // It is news, not something of yours that waits for an agent.
    assert!(!s.row(id).unwrap().is(Is::Untold));
    let d = s.detail(id).unwrap();
    let standing = |state, moved| Some(Standing { state, moved });
    assert_eq!(d.row.judged, standing(Judged::NotReady, false));
    assert_eq!(d.judgings.len(), 2);
    let j = &d.judgings[0];
    assert_eq!((j.id, j.state), (second, Judged::NotReady));
    assert_eq!(j.spent(), "9 steps · 2.0M tokens · $1.76");
    assert!(!j.moved(&d.row));

    for (state, head, moved) in [
        (PrState::Merged, "a", false),
        (PrState::Closed, "a", true),
        (PrState::Open, "b", true),
    ] {
        (p.state, p.head_sha, p.updated_at) = (state, head.into(), now());
        let t = ticket("PA-1", Phase::Progress);
        sync(&mut s, vec![], vec![t], vec![p.clone()]);
        let d = s.detail(id).unwrap();
        assert_eq!(d.judgings[0].moved(&d.row), moved, "{state:?} {head}");
        let shown = state.live().then_some(standing(Judged::NotReady, moved));
        assert_eq!(d.row.judged, shown.flatten());
    }
}
