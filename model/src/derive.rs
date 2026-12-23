//! Whose turn is it, and what is the move? Pure: everything it needs is passed in.

use std::collections::{HashMap, HashSet};

use crate::*;

/// Who "you" are at each source.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Me {
    pub jira: Option<Person>,
    pub github: Option<String>,
}

/// Local state that hangs off an item.
#[derive(Debug, Clone, Default)]
pub struct Local {
    pub claim: Option<Claim>,
    pub asks: Vec<Ask>,
    pub ops: Vec<Op>,
    pub seen: Vec<Occurrence>,
    /// When you last acknowledged it.
    pub acked_at: Option<String>,
    /// Last change here by anyone but you.
    pub news_at: Option<String>,
    /// Hash of the doc projection last pushed as the ticket's description.
    pub pushed: Option<String>,
}

pub struct World<'a> {
    pub me: &'a Me,
    pub synced: bool,
    pub docs: HashMap<&'a str, &'a Doc>,
    pub tickets: HashMap<&'a str, &'a Ticket>,
    pub prs: Vec<&'a Pr>,
    /// Live PRs by the branch others may be stacked on: `(owner, repo, branch)`.
    heads: HashMap<(&'a str, &'a str, &'a str), &'a Pr>,
    pub sentry: HashMap<&'a str, &'a Sentry>,
    pub signals: Vec<&'a Signal>,
    /// When each remote, by key, last changed in a way worth telling.
    pub news: HashMap<String, String>,
    /// Jira has answered at least once, so a ticket that isn't here isn't there.
    pub jira_read: bool,
    /// RFC 3339, UTC.
    pub now: &'a str,
}

impl<'a> World<'a> {
    pub fn new(
        me: &'a Me,
        synced: bool,
        remotes: impl IntoIterator<Item = &'a Remote>,
        now: &'a str,
    ) -> Self {
        let mut w = Self {
            me,
            synced,
            docs: HashMap::new(),
            tickets: HashMap::new(),
            prs: vec![],
            heads: HashMap::new(),
            sentry: HashMap::new(),
            signals: vec![],
            news: HashMap::new(),
            jira_read: false,
            now,
        };
        for r in remotes {
            match r {
                Remote::Doc(d) => _ = w.docs.insert(&d.name, d),
                Remote::Ticket(t) => _ = w.tickets.insert(&t.key, t),
                Remote::Pr(p) => {
                    if p.state.live() {
                        w.heads.insert((&p.owner, &p.repo, &p.head), p);
                    }
                    w.prs.push(p);
                }
                Remote::Sentry(s) => _ = w.sentry.insert(&s.id, s),
                Remote::Signal(s) => w.signals.push(s),
            }
        }
        w
    }

    fn mine(&self, pr: &Pr) -> bool {
        self.me.github.as_deref().is_none_or(|me| me == pr.author)
    }

    /// The open PR `pr` is stacked on: one in the same repo whose branch is its base.
    fn below(&self, pr: &Pr) -> Option<&'a Pr> {
        if pr.on_default || !pr.state.live() {
            return None;
        }
        (self
            .heads
            .get(&(pr.owner.as_str(), pr.repo.as_str(), pr.base.as_str())))
        .copied()
        .filter(|p| p.number != pr.number)
    }

    /// The ticket a PR belongs to: its own, else that of the PR it is stacked on.
    pub fn ticket_of(&self, pr: &'a Pr) -> Option<&'a str> {
        self.root(pr).ticket()
    }

    /// The nearest PR down the stack that names a ticket, else the bottom one.
    pub fn root(&self, pr: &'a Pr) -> &'a Pr {
        let mut at = pr;
        let mut been = HashSet::from([pr.number]);
        while at.ticket().is_none() {
            match self.below(at) {
                Some(p) if been.insert(p.number) => at = p,
                _ => break,
            }
        }
        at
    }

    /// PRs an item owns: by ticket key, by standing for one, and those its doc or links name.
    fn prs_of(&self, item: &Item, doc: Option<&Doc>) -> Vec<&'a Pr> {
        let named: HashSet<String> = doc
            .into_iter()
            .flat_map(|d| d.prs.iter().map(PrId::key))
            .chain(item.links.iter().filter_map(link_pr).map(|p| p.key()))
            .chain(item.pr.clone())
            .collect();
        let mut out: Vec<&Pr> = self
            .prs
            .iter()
            .copied()
            .filter(|p| {
                let root = self.root(p);
                match (&item.ticket, root.ticket()) {
                    (Some(k), Some(t)) if k == t => true,
                    _ => {
                        named.contains(&p.id().key())
                            || item.pr.as_ref().is_some_and(|k| *k == root.id().key())
                    }
                }
            })
            .collect();
        out.sort_by(|a, b| {
            (a.state, &a.repo, self.depth(a), a.number).cmp(&(
                b.state,
                &b.repo,
                self.depth(b),
                b.number,
            ))
        });
        out
    }

    fn depth(&self, pr: &Pr) -> usize {
        let mut n = 0;
        let mut at = self.below(pr);
        while let Some(p) = at {
            n += 1;
            if n > 50 {
                break;
            }
            at = self.below(p);
        }
        n
    }

    /// Last change by anyone but you: here, or at any of the item's sources.
    fn news_of(&self, item: &Item, prs: &[&Pr], local: &Local) -> Option<String> {
        let keys = (prs.iter().map(|p| p.id().key()))
            .chain(item.ticket.as_deref().map(ticket_key))
            .chain(
                (item.doc.as_deref().and_then(|n| self.docs.get(n)))
                    .map(|d| doc_key(&d.root, &d.name)),
            );
        keys.filter_map(|k| self.news.get(&k).cloned())
            .chain(local.news_at.clone())
            .max()
    }

    fn pr_move(&self, p: &Pr) -> Option<(Turn, Verb)> {
        if !p.state.live() {
            return None;
        }
        if !self.mine(p) {
            let asked = self
                .me
                .github
                .as_ref()
                .is_some_and(|m| p.requested.contains(m));
            return Some(if asked && p.state == PrState::Open {
                (Turn::You, Verb::ReviewPr)
            } else {
                (Turn::Others, Verb::Theirs)
            });
        }
        Some(if p.conflict {
            (Turn::You, Verb::Rebase)
        } else if p.ci == Ci::Fail {
            (Turn::You, Verb::FixCi)
        } else if p.review == Review::Changes || p.threads > 0 {
            (Turn::You, Verb::Address)
        } else if p.state == PrState::Draft {
            (Turn::You, Verb::Finish)
        } else if self.below(p).is_some() {
            (Turn::Others, Verb::Stacked)
        } else if p.review == Review::Approved || p.review == Review::None {
            (Turn::You, Verb::Merge)
        } else {
            (Turn::Others, Verb::Review)
        })
    }

    pub fn row(&self, item: &Item, local: Local, children_started: bool) -> Row {
        let mut ticket = item
            .ticket
            .as_deref()
            .and_then(|k| self.tickets.get(k))
            .map(|t| (*t).clone());
        // A write shows at once; a failed one shows as failed, over what Jira still says.
        if let Some(t) = &mut ticket {
            for op in &local.ops {
                if matches!(op.state, OpState::Queued | OpState::Sending)
                    && op.target.as_ref() == Some(&t.key)
                {
                    op.write.apply(t);
                }
            }
        }
        let ticket = ticket.as_ref();
        let doc = item.doc.as_deref().and_then(|n| self.docs.get(n)).copied();
        let prs = self.prs_of(item, doc);
        let sentry: Vec<&Sentry> = item
            .links
            .iter()
            .filter(|l| l.kind == "sentry")
            .filter_map(|l| self.sentry.get(str_field(&l.reference, "id")).copied())
            .collect();
        let drift = self.drift(ticket, doc, &prs, &local, children_started);
        let mine = match (ticket.and_then(|t| t.assignee.as_ref()), &self.me.jira) {
            (Some(a), Some(me)) => a.id == me.id,
            (Some(_), None) => false,
            (None, _) => true,
        };
        let mut next = self.next(item, ticket, doc, &prs, &sentry, &local, &drift, mine);
        next.sort_by_key(|n| (n.turn, n.verb));

        let news = self.news_of(item, &prs, &local);
        let news = news.as_deref().unwrap_or("");
        let looked = local.acked_at.as_deref();
        let closed = next.first().is_some_and(|n| n.turn == Turn::Closed);
        // A ruling a doc leaves open can be set aside; an agent's question can't.
        let pressing = local.asks.iter().any(|a| a.answer.is_none())
            || (next.iter()).any(|n| matches!(n.verb, Verb::Retry | Verb::Recurred | Verb::Chase));
        let updated_at = prs
            .iter()
            .map(|p| p.updated_at.as_str())
            .chain(ticket.map(|t| t.updated_at.as_str()))
            .chain(local.news_at.as_deref().filter(|_| !self.synced))
            .chain(
                [item.updated_at.as_str()]
                    .into_iter()
                    .filter(|_| !self.synced || ticket.is_none()),
            )
            .max()
            .unwrap_or(&item.updated_at)
            .to_string();

        Row {
            id: item.id,
            rev: item.rev,
            key: item.ticket.clone(),
            url: ticket
                .map(|t| t.url.clone())
                .or_else(|| doc.and_then(|d| d.url.clone()))
                .or_else(|| {
                    item.pr
                        .is_some()
                        .then(|| prs.first().map(|p| p.url.clone()))
                        .flatten()
                }),
            title: doc
                .map(|d| d.title.clone())
                .or_else(|| ticket.map(|t| t.title.clone()))
                .unwrap_or_else(|| item.title.clone()),
            kind: match (ticket, item.doc.is_some(), item.pr.is_some()) {
                (Some(t), ..) => t.issue_type.clone(),
                (None, true, _) => "idea".into(),
                (None, _, true) => "pr".into(),
                _ => "local".into(),
            },
            stage: doc.map(|d| d.stage),
            phase: ticket.map(|t| t.phase),
            priority: doc
                .and_then(|d| d.priority)
                .or_else(|| ticket.and_then(|t| t.priority)),
            assignee: ticket.and_then(|t| t.assignee.clone()),
            mine,
            parent: ticket.and_then(|t| t.parent.clone()),
            prs: prs
                .iter()
                .map(|p| RowPr {
                    pr: (*p).clone(),
                    stacked_on: self.below(p).map(|b| b.number),
                    next: self.pr_move(p).map(|(_, v)| v),
                })
                .collect(),
            next,
            drift,
            claim: local.claim,
            asks: local.asks,
            ops: local.ops,
            sentry: sentry.into_iter().cloned().collect(),
            signals: self
                .signals
                .iter()
                .filter(|s| {
                    names(&s.item, item) || prs.iter().any(|p| p.state.live() && p.head == s.item)
                })
                .map(|s| (*s).clone())
                .collect(),
            links: item.links.clone(),
            brief: item.brief.clone(),
            seen: local.seen,
            waiting: item.waiting.clone(),
            closed: item.closed.clone(),
            unread: looked.map_or(!news.is_empty(), |at| news > at),
            quiet: !closed && !pressing && looked.is_some_and(|at| news <= at),
            updated_at,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn next(
        &self,
        item: &Item,
        ticket: Option<&Ticket>,
        doc: Option<&Doc>,
        prs: &[&Pr],
        sentry: &[&Sentry],
        local: &Local,
        drift: &[Drift],
        mine: bool,
    ) -> Vec<Next> {
        let mut out: Vec<Next> = vec![];
        let one = |turn, verb, target: Option<String>| Next {
            turn,
            verb,
            target,
            url: None,
            count: 1,
            since: None,
        };
        let working = local.claim.as_ref().filter(|c| !c.stale);
        // A live claim means the work is in hand.
        let hands = if working.is_some() {
            Turn::Agents
        } else {
            Turn::You
        };

        if let Some(a) = local.asks.iter().find(|a| a.answer.is_none()) {
            let n = local.asks.iter().filter(|a| a.answer.is_none()).count();
            out.push(Next {
                count: n as u32,
                since: Some(a.at.clone()),
                ..one(Turn::You, Verb::Answer, Some(a.by.clone()))
            });
        } else if let Some(d) = doc.filter(|d| {
            // Before the feature stage an open question is part of the idea, not a hold-up.
            d.stage == Stage::Feature
                && !d.rulings.is_empty()
                && !ticket.is_some_and(|t| t.phase.closed())
        }) {
            out.push(Next {
                count: d.rulings.len() as u32,
                url: d.url.clone(),
                ..one(Turn::You, Verb::Answer, Some(d.name.clone()))
            });
        }
        let failed: Vec<&Op> = (local.ops.iter())
            .filter(|o| o.state == OpState::Failed)
            .collect();
        if let Some(o) = failed.first() {
            out.push(Next {
                count: failed.len() as u32,
                since: Some(o.at.clone()),
                ..one(Turn::You, Verb::Retry, Some(o.write.field().into()))
            });
        }

        // PR moves, grouped by what they are.
        let mut moves: Vec<Next> = vec![];
        for p in prs {
            let Some((turn, verb)) = self.pr_move(p) else {
                continue;
            };
            let turn = match verb {
                Verb::Rebase | Verb::FixCi | Verb::Address | Verb::Finish => hands,
                _ => turn,
            };
            match moves.iter_mut().find(|n| n.verb == verb) {
                Some(n) => {
                    n.count += 1;
                    n.since = n.since.take().min(Some(p.updated_at.clone()));
                }
                None => moves.push(Next {
                    url: Some(p.url.clone()),
                    since: Some(p.updated_at.clone()),
                    ..one(turn, verb, Some(p.id().short()))
                }),
            }
        }

        // What it stood for is no longer there.
        let gone = self.synced
            && ticket.is_none()
            && doc.is_none()
            && (item.doc.is_some() || (item.ticket.is_some() && self.jira_read));
        let pr_over = item.pr.is_some()
            && ticket.is_none()
            && !prs.is_empty()
            && prs.iter().all(|p| !p.state.live());
        let over = match ticket {
            Some(t) if self.synced => t.phase.closed(),
            _ => item.closed.is_some() || gone || pr_over,
        };
        if over {
            let ended = (item.closed.as_ref().and_then(|c| c.at.as_deref()))
                .max(local.acked_at.as_deref())
                .unwrap_or(&item.updated_at);
            let again: Vec<_> = sentry
                .iter()
                .filter(|s| item.closed.is_some() && s.last_seen.as_str() > ended)
                .collect();
            if let Some(s) = again.first() {
                out.push(Next {
                    count: again.len() as u32,
                    url: Some(s.url.clone()),
                    since: Some(s.last_seen.clone()),
                    ..one(Turn::You, Verb::Recurred, Some(s.id.clone()))
                });
            }
            if let Some(d) = doc {
                out.push(Next {
                    url: d.url.clone(),
                    ..one(hands, Verb::Fold, Some(d.name.clone()))
                });
            }
            // A closed ticket's open PRs still want something; its waits don't matter.
            out.extend(moves.into_iter().filter(|n| n.turn != Turn::Others));
            if out.is_empty() {
                // Never looked at: any news is new.
                let news = self
                    .news_of(item, prs, local)
                    .is_some_and(|n| local.acked_at.as_ref().is_none_or(|at| n > *at));
                out.push(if news && !gone {
                    let how = item.closed.as_ref().map(|c| c.outcome.key().to_string());
                    one(Turn::You, Verb::Check, how)
                } else {
                    one(Turn::Closed, Verb::Closed, None)
                });
            }
            return out;
        }

        if !mine {
            let who = ticket
                .and_then(|t| t.assignee.as_ref())
                .map(|p| p.name.clone());
            // Your own PRs on their ticket are still yours.
            out.extend(moves.into_iter().filter(|n| n.turn != Turn::Others));
            out.push(one(Turn::Others, Verb::Theirs, who));
            return out;
        }

        if let Some(w) = &item.waiting {
            let due = w.until.as_deref().is_some_and(|d| d <= &self.now[..10]);
            let who = w.on.clone().or_else(|| w.until.clone());
            if !due {
                // Set aside on purpose: only questions and failures get past it.
                out.push(one(Turn::Others, Verb::Wait, who));
                return out;
            }
            out.push(one(Turn::You, Verb::Chase, who));
        }

        let any = !moves.is_empty();
        out.extend(moves);
        let fixes: Vec<&Drift> = drift.iter().filter(|d| d.fix.is_some()).collect();
        if !fixes.is_empty() {
            let fields: Vec<&str> = fixes.iter().map(|d| d.field.as_str()).collect();
            out.push(Next {
                count: fixes.len() as u32,
                ..one(Turn::You, Verb::Sync, Some(fields.join(", ")))
            });
        }
        if let Some(c) = working {
            out.push(Next {
                since: Some(c.at.clone()),
                ..one(Turn::Agents, Verb::Working, Some(c.actor.clone()))
            });
        }
        let merged = prs.iter().any(|p| p.state == PrState::Merged);
        let epic = ticket.is_some_and(|t| t.issue_type == "epic");
        let started = ticket.is_some_and(|t| matches!(t.phase, Phase::Progress | Phase::Review));
        let stage = doc.map(|d| d.stage);
        let shelved = !started && matches!(stage, Some(Stage::Backlog | Stage::Design));
        let landed = self.synced && !epic && !any && merged && !shelved;
        if !landed && (any || working.is_some() || item.waiting.is_some()) {
            return out;
        }
        out.push(if epic {
            one(Turn::Queue, Verb::Queued, None)
        } else if landed {
            one(hands, Verb::CloseOut, prs.first().map(|p| p.id().short()))
        } else if stage == Some(Stage::Feature) || started {
            Next {
                url: doc.and_then(|d| d.url.clone()),
                ..one(hands, Verb::Start, None)
            }
        } else if stage == Some(Stage::Design) {
            one(Turn::Queue, Verb::Held, None)
        } else if self.synced {
            one(Turn::Queue, Verb::Queued, None)
        } else {
            one(hands, Verb::PickUp, None)
        });
        out
    }

    /// Where the ticket disagrees with what its doc and PRs say it should be.
    fn drift(
        &self,
        ticket: Option<&Ticket>,
        doc: Option<&Doc>,
        prs: &[&Pr],
        local: &Local,
        children_started: bool,
    ) -> Vec<Drift> {
        let mut out = vec![];
        let Some(t) = ticket.filter(|_| self.synced) else {
            if let Some(k) = doc
                .and_then(|d| d.ticket.as_ref())
                .filter(|_| ticket.is_none())
            {
                let known = self.tickets.contains_key(k.as_str());
                out.push(Drift {
                    field: "ticket".into(),
                    have: k.clone(),
                    want: if known {
                        "its own: another doc has it"
                    } else {
                        "one that exists"
                    }
                    .into(),
                    fix: None,
                });
            }
            if let Some(d) = doc.filter(|d| d.stage == Stage::Feature && d.ticket.is_none()) {
                out.push(Drift {
                    field: "ticket".into(),
                    have: "none".into(),
                    want: d.title.clone(),
                    fix: None,
                });
            }
            return out;
        };
        let mut field = |field: &str, have: String, want: String, fix| {
            out.push(Drift {
                field: field.into(),
                have,
                want,
                fix,
            });
        };
        if t.phase.closed() {
            if let Some(d) = doc {
                field("doc", d.path.clone(), "folded".into(), None);
            }
            return out;
        }
        // Only your own PRs are all known, so only they say how far the work is.
        let live: Vec<&&Pr> = prs
            .iter()
            .filter(|p| p.state.live() && self.mine(p))
            .collect();
        let want = if t.issue_type == "epic" {
            children_started.then_some(Phase::Progress)
        } else if live.iter().any(|p| p.state == PrState::Open) {
            Some(Phase::Review)
        } else if !live.is_empty() {
            Some(Phase::Progress)
        } else if doc.is_some_and(|d| d.stage == Stage::Feature) {
            // Review without a PR in sight may be someone else's PR.
            Some(t.phase.max(Phase::Progress))
        } else {
            None
        };
        if let Some(want) =
            want.filter(|w| *w != t.phase && !(t.issue_type == "epic" && t.phase != Phase::Todo))
        {
            field(
                "status",
                t.phase.name().into(),
                want.name().into(),
                Some(Write::Status(want)),
            );
        }
        if let Some(d) = doc {
            if let Some(p) = d.priority.filter(|p| Some(*p) != t.priority) {
                field(
                    "priority",
                    t.priority.map_or("none", Priority::name).into(),
                    p.name().into(),
                    Some(Write::Priority(p)),
                );
            }
            // Only once you have pushed it: a first push is a choice, not drift.
            let want = project(d);
            if local.pushed.as_ref().is_some_and(|h| *h != hash(&want)) {
                field(
                    "description",
                    "last pushed".into(),
                    "doc changed since".into(),
                    Some(Write::Description(want)),
                );
            }
        }
        out
    }
}

/// The description a doc gives its ticket: its opening, where it stands, and where to read on.
pub fn project(d: &Doc) -> String {
    let mut s = d.lede.trim().to_string();
    for (label, text) in [("Status", &d.status), ("Next", &d.next)] {
        if !text.trim().is_empty() {
            s.push_str(&format!("\n\n**{label}:** {}", text.trim()));
        }
    }
    if let Some(u) = &d.url {
        s.push_str(&format!("\n\n[{}]({u})", d.path));
    }
    s.trim().to_string()
}

/// FNV-1a over the text without spacing and emphasis, which a round trip through Jira may move.
pub fn hash(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let kept =
        (text.chars()).filter(|c| !c.is_whitespace() && !matches!(c, '*' | '_' | '`' | '~' | '\\'));
    let mut buf = [0; 4];
    for c in kept {
        for b in c.encode_utf8(&mut buf).bytes() {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{h:016x}")
}

fn names(reference: &str, item: &Item) -> bool {
    let r = reference.trim().trim_start_matches('#');
    item.ticket.as_deref() == Some(r)
        || item.doc.as_deref() == Some(r)
        || item.id.to_string() == r
        || item
            .pr
            .as_deref()
            .is_some_and(|k| k.ends_with(&format!("/{}", r.to_lowercase())))
}

pub fn link_pr(l: &Link) -> Option<PrId> {
    (l.kind == "github_pr").then(|| PrId {
        owner: str_field(&l.reference, "owner").into(),
        repo: str_field(&l.reference, "repo").into(),
        number: pr_number(&l.reference),
    })
}

#[cfg(test)]
#[path = "derive_tests.rs"]
mod tests;
