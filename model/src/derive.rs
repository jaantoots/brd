//! Where an item stands and what is true of it. Pure: everything it needs is passed in.

use std::collections::{HashMap, HashSet};

use crate::review::Progress;
use crate::rules::{Check, Rules, Shows, TicketFrom};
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
    /// What no session has been told.
    pub untold: Vec<String>,
    pub seen: Vec<Occurrence>,
    /// When you last acknowledged it.
    pub acked_at: Option<String>,
    /// Last change here by anyone but you.
    pub news_at: Option<String>,
    pub pushed: Option<Pushed>,
}

/// The description brd last wrote on the ticket, as hashes.
#[derive(Debug, Clone, PartialEq)]
pub struct Pushed {
    /// As the doc had it.
    pub wanted: String,
    /// As Jira gives it back.
    pub left: String,
}

/// Whether the ticket's description is someone's own doing, not what brd last wrote. Clearing it is too.
pub fn edited(t: &Ticket, pushed: Option<&Pushed>) -> bool {
    match pushed {
        Some(p) => p.left != hash(&t.description),
        None => !t.description.trim().is_empty(),
    }
}

pub struct World<'a> {
    pub me: &'a Me,
    pub synced: bool,
    /// How docs, tickets and PRs should fit together.
    pub rules: Rules,
    pub docs: HashMap<&'a str, &'a Doc>,
    pub tickets: HashMap<&'a str, &'a Ticket>,
    pub prs: Vec<&'a Pr>,
    /// Live PRs by the branch others may be stacked on: `(owner, repo, branch)`.
    heads: HashMap<(&'a str, &'a str, &'a str), &'a Pr>,
    pub sentry: HashMap<&'a str, &'a Sentry>,
    pub signals: Vec<&'a Signal>,
    /// When each remote, by key, last changed in a way worth telling.
    pub news: HashMap<String, String>,
    /// How far you are with the code of each PR, by key.
    pub progress: HashMap<String, Progress>,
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
            rules: Rules::default(),
            docs: HashMap::new(),
            tickets: HashMap::new(),
            prs: vec![],
            heads: HashMap::new(),
            sentry: HashMap::new(),
            signals: vec![],
            news: HashMap::new(),
            progress: HashMap::new(),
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

    /// The ticket a PR belongs to, from the first place in the rules that gives one.
    pub fn ticket_of(&self, pr: &Pr) -> Option<String> {
        self.ticket_from(pr, &mut HashSet::new())
    }

    fn ticket_from(&self, pr: &Pr, been: &mut HashSet<u64>) -> Option<String> {
        if !been.insert(pr.number) {
            return None;
        }
        let places = &self.rules.pull_requests.ticket_from;
        places.iter().find_map(|place| match place {
            // A title can also start with the key of a project that isn't this one.
            TicketFrom::Title => {
                let key = pr.ticket().map(String::from);
                key.or_else(|| self.rules.key_in(&pr.title))
            }
            TicketFrom::Branch => self.rules.key_in(&pr.head),
            TicketFrom::Stack => self.ticket_from(self.below(pr)?, been),
        })
    }

    /// The bottom of the stack a PR without a ticket is in, short of one that has a ticket.
    pub fn root(&self, pr: &'a Pr) -> &'a Pr {
        let mut at = pr;
        let mut been = HashSet::from([pr.number]);
        while let Some(p) =
            (self.below(at)).filter(|p| been.insert(p.number) && self.ticket_of(p).is_none())
        {
            at = p;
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
                let of = self.ticket_of(p);
                match (&item.ticket, &of) {
                    (Some(k), Some(t)) if k == t => true,
                    _ => {
                        named.contains(&p.id().key())
                            || (of.is_none() && named.contains(&root.id().key()))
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

    fn pr_facts(&self, p: &Pr) -> Vec<Is> {
        if !p.state.live() {
            return vec![];
        }
        let draft = p.state == PrState::Draft;
        let stacked = self.below(p).is_some();
        let label = (self.rules.approval.as_ref()).and_then(|a| p.label(&a.label));
        let ready = !draft
            && match self.rules.shows(&p.repo) {
                Some(Shows::Label) => label.is_some(),
                Some(Shows::OutOfDraft) => true,
                _ => false,
            };
        let progress = self.progress.get(&p.id().key());
        // Once you have reviewed all of it, what came after the label is no news.
        let moved = label.is_some_and(|l| l.at.as_ref().is_some_and(|at| p.written_at > *at))
            && !progress.is_some_and(|r| r.done());
        let pushed = progress.is_some_and(|r| r.moved && !r.done());
        let asked = !self.mine(p)
            && self
                .me
                .github
                .as_ref()
                .is_some_and(|m| p.requested.contains(m));
        [
            (p.ci == Ci::Fail, Is::CiFailing),
            (p.conflict, Is::Conflict),
            (p.review == Review::Changes, Is::Changes),
            (p.threads > 0, Is::Threads),
            (ready && moved, Is::Moved),
            (pushed, Is::Pushed),
            (p.review == Review::Approved, Is::Approved),
            (ready && p.review != Review::Approved, Is::Ready),
            (asked && !draft, Is::ReviewAsked),
            (!draft && !ready && p.review != Review::Approved, Is::Out),
            (draft, Is::Draft),
            (stacked, Is::Stacked),
        ]
        .into_iter()
        .filter_map(|(yes, is)| yes.then_some(is))
        .collect()
    }

    /// The write that says a PR is ready for approval, unless it is through or not yours.
    fn mark(&self, p: &Pr) -> Option<Write> {
        let open = p.state == PrState::Open;
        if !self.mine(p) || !p.state.live() || open && p.review == Review::Approved {
            return None;
        }
        match self.rules.shows(&p.repo)? {
            Shows::Label if open => Some(Write::Label(Labelling {
                name: self.rules.approval.as_ref()?.label.clone(),
                on: true,
            })),
            Shows::OutOfDraft => Some(Write::Draft(false)),
            _ => None,
        }
    }

    /// Whether nothing is left to settle: each open PR that needs an approval is ready for it or
    /// has it, and there is one.
    fn settled(&self, prs: &[&Pr]) -> bool {
        let mut need = (prs.iter())
            .filter(|p| p.state.live() && self.rules.shows(&p.repo) != Some(Shows::None))
            .peekable();
        need.peek().is_some()
            && need.all(|p| {
                let is = self.pr_facts(p);
                is.contains(&Is::Ready) || is.contains(&Is::Approved) && !is.contains(&Is::Draft)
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
        let prs: Vec<Pr> = (self.prs_of(item, doc).into_iter())
            .map(|p| {
                let mut p = p.clone();
                let key = p.id().key();
                for op in &local.ops {
                    if matches!(op.state, OpState::Queued | OpState::Sending)
                        && op.target.as_ref() == Some(&key)
                    {
                        op.write.apply_to_pr(&mut p, op);
                    }
                }
                p
            })
            .collect();
        let prs: Vec<&Pr> = prs.iter().collect();
        let sentry: Vec<&Sentry> = item
            .links
            .iter()
            .filter(|l| l.kind == "sentry")
            .filter_map(|l| self.sentry.get(str_field(&l.reference, "id")).copied())
            .collect();
        let drift = self.drift(ticket, doc, &local, children_started);
        let mine = match (ticket.and_then(|t| t.assignee.as_ref()), &self.me.jira) {
            (Some(a), Some(me)) => a.id == me.id,
            (Some(_), None) => false,
            (None, _) => true,
        };
        let gone = self.gone(item, ticket, doc);
        let over = gone || self.over(item, ticket, &prs);
        let optional = |d: &Doc| self.rules.needs_ticket(&d.stage).is_none();
        let status = match (ticket.map(|t| t.phase), doc) {
            _ if over => Status::Closed,
            _ if item.hidden => Status::Hidden,
            _ if self.settled(&prs) => Status::Approval,
            (Some(Phase::Todo), _) => Status::Todo,
            (Some(_), _) => Status::Progress,
            (None, Some(d)) if optional(d) => Status::Idea,
            _ => Status::Open,
        };
        let facts = if gone {
            vec![]
        } else {
            self.facts(item, over, &prs, &sentry, &local, &drift)
        };

        let news = self.news_of(item, &prs, &local);
        let news = news.as_deref().unwrap_or("");
        let looked = local.acked_at.as_deref();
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
            number: item.number,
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
            status,
            stage: doc.map(|d| d.stage.clone()),
            doc: doc.map(|d| d.name.clone()),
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
                    is: self.pr_facts(p),
                    progress: self.progress.get(&p.id().key()).cloned(),
                    mark: self.mark(p),
                    mine: self.mine(p),
                })
                .collect(),
            facts,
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
            unread: !gone
                && status != Status::Hidden
                && looked.map_or(!news.is_empty(), |at| news > at),
            updated_at,
        }
    }

    /// What it stood for is no longer there.
    fn gone(&self, item: &Item, ticket: Option<&Ticket>, doc: Option<&Doc>) -> bool {
        self.synced
            && ticket.is_none()
            && doc.is_none()
            && (item.doc.is_some() || (item.ticket.is_some() && self.jira_read))
    }

    /// Whether it has ended, as last read. What is merely no longer there hasn't.
    pub fn ended(&self, item: &Item) -> bool {
        let ticket = (item.ticket.as_deref()).and_then(|k| self.tickets.get(k).copied());
        let doc = item.doc.as_deref().and_then(|n| self.docs.get(n)).copied();
        self.over(item, ticket, &self.prs_of(item, doc))
    }

    /// Whether it has ended: at its source, or here when it is local. Jira closes a ticket when any of
    /// its PRs merges, so it takes the others too.
    fn over(&self, item: &Item, ticket: Option<&Ticket>, prs: &[&Pr]) -> bool {
        let pr_over = item.pr.is_some()
            && ticket.is_none()
            && !prs.is_empty()
            && prs.iter().all(|p| !p.state.live());
        match ticket {
            Some(t) if self.synced => t.phase.closed() && !prs.iter().any(|p| p.state.live()),
            _ => item.closed.is_some() || pr_over,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn facts(
        &self,
        item: &Item,
        over: bool,
        prs: &[&Pr],
        sentry: &[&Sentry],
        local: &Local,
        drift: &[Drift],
    ) -> Vec<Fact> {
        let mut out: Vec<Fact> = vec![];
        let mut say = |is, target: Option<String>, url: Option<String>, count: usize| {
            if count > 0 {
                out.push(Fact {
                    is,
                    target,
                    url,
                    count: count as u32,
                });
            }
        };
        let asks: Vec<&Ask> = (local.asks.iter()).filter(|a| a.answer.is_none()).collect();
        say(
            Is::Question,
            asks.first().map(|a| a.by.clone()),
            None,
            asks.len(),
        );
        say(
            Is::Untold,
            local.untold.last().cloned(),
            None,
            local.untold.len(),
        );
        let failed: Vec<&Op> = (local.ops.iter())
            .filter(|o| o.state == OpState::Failed)
            .collect();
        let field = failed.first().map(|o| o.write.field().to_string());
        say(Is::Refused, field, None, failed.len());
        if let Some(c) = &item.closed {
            let ended =
                (c.at.as_deref().max(local.acked_at.as_deref())).unwrap_or(&item.updated_at);
            let again: Vec<_> = (sentry.iter())
                .filter(|s| over && s.last_seen.as_str() > ended)
                .collect();
            let first = again.first();
            say(
                Is::Recurred,
                first.map(|s| s.id.clone()),
                first.map(|s| s.url.clone()),
                again.len(),
            );
        }
        let fields: Vec<&str> = drift.iter().map(|d| d.field.as_str()).collect();
        say(Is::Differs, Some(fields.join(", ")), None, fields.len());
        if !over {
            if let Some(w) = &item.waiting {
                let due = w.until.as_deref().is_some_and(|d| d <= &self.now[..10]);
                let who = w.on.clone().or_else(|| w.until.clone());
                say(if due { Is::Due } else { Is::Waiting }, who, None, 1);
            }
            let merged = prs.iter().filter(|p| p.state == PrState::Merged).count();
            if !prs.iter().any(|p| p.state.live()) {
                say(Is::Merged, None, None, merged);
            }
        }
        for p in prs {
            for is in self.pr_facts(p) {
                match out.iter_mut().find(|f| f.is == is) {
                    Some(f) => f.count += 1,
                    None => out.push(Fact {
                        is,
                        target: Some(p.id().short()),
                        url: Some(p.url.clone()),
                        count: 1,
                    }),
                }
            }
        }
        out.sort_by_key(|f| f.is);
        out
    }

    /// The checks that don't hold for the ticket.
    fn drift(
        &self,
        ticket: Option<&Ticket>,
        doc: Option<&Doc>,
        local: &Local,
        children_started: bool,
    ) -> Vec<Drift> {
        let drift = |field: &str, have: &str, want: String, fix, rule: Option<&Check>| Drift {
            field: field.into(),
            have: have.into(),
            want,
            fix,
            rule: rule.map(|c| c.rule.clone()),
        };
        let mut out = vec![];
        if !self.synced {
            return out;
        }
        let Some(t) = ticket else {
            let Some(d) = doc else { return out };
            match &d.ticket {
                Some(k) => {
                    let known = self.tickets.contains_key(k.as_str());
                    let want = match known {
                        true => "its own: another doc has it",
                        false => "one that exists",
                    };
                    out.push(drift("ticket", k, want.into(), None, None));
                }
                None => out.extend(
                    (self.rules.needs_ticket(&d.stage))
                        .map(|c| drift("ticket", "none", "required".into(), None, Some(c))),
                ),
            }
            return out;
        };
        let started_epic = t.issue_type == "epic" && children_started;
        let about = |c: &&Check| match c.on.as_str() {
            "doc" => doc.is_some(),
            "started-epic" => started_epic,
            stage => doc.is_some_and(|d| d.stage == stage),
        };
        let checks: Vec<&Check> = self.rules.checks.iter().filter(about).collect();
        let closed = t.phase.closed();
        // The first that fails says it.
        let status = checks
            .iter()
            .find(|c| !c.status.is_empty() && !c.status.contains(&t.phase));
        if let Some(c) = status {
            // Opening a closed ticket again is not brd's to offer.
            let set = c.set.filter(|_| !closed);
            let want = match set {
                Some(p) => p.name().into(),
                None => c
                    .status
                    .iter()
                    .map(|p| p.name())
                    .collect::<Vec<_>>()
                    .join(" or "),
            };
            let fix = set.map(Write::Status);
            out.push(drift("status", t.phase.name(), want, fix, Some(c)));
        }
        let Some(d) = doc.filter(|_| !closed) else {
            return out;
        };
        if let Some(c) = checks.iter().find(|c| c.priority.is_some())
            && let Some(p) = d.priority.filter(|p| Some(*p) != t.priority)
        {
            let have = t.priority.map_or("none", Priority::name);
            let fix = Some(Write::Priority(p));
            out.push(drift("priority", have, p.name().into(), fix, Some(c)));
        }
        if let Some(c) = checks.iter().find(|c| c.title.is_some())
            && d.title != t.title
        {
            let fix = Some(Write::Title(d.title.clone()));
            out.push(drift("title", &t.title, d.title.clone(), fix, Some(c)));
        }
        if let Some(c) = checks.iter().find(|c| c.description.is_some()) {
            let (want, pushed) = (project(d), local.pushed.as_ref());
            let (have, now) = (hash(&t.description), hash(&want));
            // Jira may not give back quite what it was given.
            let last = pushed.is_some_and(|p| p.wanted == now && p.left == have);
            if have != now && !last {
                let (have, want, fix) = if edited(t, pushed) {
                    ("written in Jira", "the doc's, over it", None)
                } else if d.unpushed() {
                    ("behind the doc", "the doc's, once that is pushed", None)
                } else {
                    (
                        "behind the doc",
                        "the doc's",
                        Some(Write::Description(want)),
                    )
                };
                out.push(drift("description", have, want.into(), fix, Some(c)));
            }
        }
        out
    }
}

/// The description a doc gives its ticket: what it says but for how far it is, and where it is.
pub fn project(d: &Doc) -> String {
    let mut s = d.body.trim().to_string();
    if let Some(u) = d.permalink.as_ref().or(d.url.as_ref()) {
        s.push_str(&format!("\n\n[{}]({u})", d.path));
    }
    s.trim().to_string()
}

/// The text with its links to files on the git host at whichever commit is there now: a link that is
/// only pinned to another commit is no change.
pub fn unpinned(text: &str) -> String {
    let mut parts = text.split("/blob/");
    let mut out = parts.next().unwrap_or_default().to_string();
    for p in parts {
        out.push_str("/blob/");
        match p.split_once('/') {
            Some((at, path)) if !at.contains(char::is_whitespace) => {
                out.push_str("HEAD/");
                out.push_str(path);
            }
            _ => out.push_str(p),
        }
    }
    out
}

/// FNV-1a over the text without spacing and emphasis, which a round trip through Jira may move, and
/// without the commits its links are pinned to.
pub fn hash(text: &str) -> String {
    let text = unpinned(text);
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
        || item.number.is_some_and(|n| n.to_string() == r)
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
