//! One pass over a board's sources: work out what to look up, fetch it in parallel without holding
//! the store, and store the result.

use std::sync::Mutex;

use crate::sources::{docs, exec, github::Github, jira::Jira, sentry};
use crate::store::{self, Fetched, Store};
use brd_model::derive::Me;
use brd_model::*;

/// Recently closed work is still shown until you have seen it.
const RECENT_DAYS: i64 = 14;

pub fn run(store: &Mutex<Store>, slug: &str) -> store::Result<()> {
    let (board, wanted, mut rules) = {
        let s = store.lock().expect("store lock");
        let board = s.board(slug)?;
        let wanted = s.wanted(&board)?;
        let rules = s.rules(&board)?;
        (board, wanted, rules)
    };
    let mut src = board.sources.clone();
    let since = (chrono::Utc::now() - chrono::Duration::days(RECENT_DAYS))
        .format("%Y-%m-%d")
        .to_string();

    // Docs are local and name PRs and tickets, so they come first.
    let read = src
        .docs
        .as_ref()
        .map(|d| (d.root.clone(), docs::read(&d.root)));
    if let Some((_, Ok(t))) = &read {
        rules = t.rules.clone();
    }
    // Unreadable just now: Jira is still searched by those last read.
    rules.fill(&mut src);
    let src = &src;
    let mut tickets = wanted.tickets.clone();
    let mut prs = wanted.prs.clone();
    if let Some((_, Ok(t))) = &read {
        tickets.extend(t.docs.iter().filter_map(|d| d.ticket.clone()));
        prs.extend(t.docs.iter().flat_map(|d| d.prs.iter().cloned()));
    }

    let mut f = Fetched::default();
    let mut said = |source: &str, error: Option<String>| f.states.push((source.into(), error));
    std::thread::scope(|s| {
        let jira = src.jira.as_ref().map(|j| {
            let (known, tickets) = (wanted.me.jira.clone(), &tickets);
            s.spawn(move || -> Result<_, String> {
                let api = Jira::new(&j.site)?;
                let me = known.map_or_else(|| api.me(), Ok)?;
                let own = j.jql.as_deref().map(|q| api.search(q)).transpose()?;
                let mut more: Vec<String> = (tickets.iter())
                    .filter(|k| !own.iter().flatten().any(|t| t.key == **k))
                    .cloned()
                    .collect();
                more.sort();
                let found = api.by_key(&more)?;
                let missing: Vec<String> = (more.into_iter())
                    .filter(|k| !found.iter().any(|t| t.key == *k) && api.missing(k))
                    .collect();
                Ok((me, own, found, missing))
            })
        });
        let github = (src.github.is_some() || !prs.is_empty()).then(|| {
            let org = src.github.as_ref().map(|g| g.org.as_str());
            let (prs, known, since) = (&prs, &wanted.known, &since);
            s.spawn(move || Github::new()?.fetch(org, since, prs, known))
        });
        let issues = (!wanted.sentry.is_empty()).then(|| {
            let ids = &wanted.sentry;
            s.spawn(move || sentry::read(ids))
        });
        let cwd = src.docs.as_ref().map(|d| d.root.as_str());
        let execs: Vec<_> = src
            .exec
            .iter()
            .map(|e| (e.name.clone(), s.spawn(move || exec::run(e, cwd))))
            .collect();

        let crashed = |_| Err("the lookup crashed".to_string());
        let mut me = Me::default();
        if let Some(h) = jira {
            match h.join().unwrap_or_else(crashed) {
                Ok((who, own, more, missing)) => {
                    me.jira = Some(who);
                    f.missing = missing;
                    f.tickets = own;
                    f.referred.extend(more.into_iter().map(Remote::Ticket));
                    said("jira", None);
                }
                Err(e) => said("jira", Some(e)),
            }
        }
        if let Some(h) = github {
            match h
                .join()
                .unwrap_or_else(|_| Err("the lookup crashed".into()))
            {
                Ok((login, prs, unsure)) => {
                    f.unsure = unsure;
                    me.github = Some(login).filter(|l| !l.is_empty());
                    f.referred.extend(prs.into_iter().map(Remote::Pr));
                    said("github", None);
                }
                Err(e) => said("github", Some(e)),
            }
        }
        if let Some(h) = issues {
            match h
                .join()
                .unwrap_or_else(|_| Err("the lookup crashed".into()))
            {
                Ok(r) => {
                    f.referred.extend(r);
                    said("sentry", None);
                }
                Err(e) => said("sentry", Some(e)),
            }
        }
        for (name, h) in execs {
            match h
                .join()
                .unwrap_or_else(|_| Err("the command crashed".into()))
            {
                Ok(signals) => {
                    f.signals.push((name.clone(), signals));
                    said(&name, None);
                }
                Err(e) => said(&name, Some(e)),
            }
        }
        f.me = me;
    });
    // The lookups took a while: store the docs as they are now, not as they were.
    match read.map(|(root, _)| (root.clone(), docs::read(&root))) {
        Some((root, Ok(docs))) => {
            f.docs = Some((root, docs));
            f.states.push(("docs".into(), None));
        }
        Some((_, Err(e))) => f.states.push(("docs".into(), Some(e))),
        None => {}
    }
    store.lock().expect("store lock").apply(&board, f)
}

/// Read only the docs, and store them only if they changed: cheap enough to do every few seconds,
/// so an edited doc shows almost at once.
pub fn docs_only(store: &Mutex<Store>, slug: &str) -> store::Result<()> {
    let board = store.lock().expect("store lock").board(slug)?;
    let Some(src) = &board.sources.docs else {
        return Ok(());
    };
    let Ok(read) = docs::read(&src.root) else {
        return Ok(()); // the full pass says why
    };
    let mut s = store.lock().expect("store lock");
    if s.docs(&src.root)? == read.docs && s.rules(&board)? == read.rules {
        return Ok(());
    }
    s.apply(
        &board,
        Fetched {
            docs: Some((src.root.clone(), read)),
            ..Default::default()
        },
    )
}
