//! The item panel: every move on it, its PRs, what its doc or ticket says, and what happened.

use std::sync::Arc;

use brd_model::{Write, *};
use leptos::prelude::*;

use crate::app::{App, Beside, Pane, Place, use_app};
use crate::groups::{Section, Sel, section};
use crate::icons::{self, Icon, ic};
use crate::keys::{self, Act, tip};
use crate::list::{cell, change, held, ring};
use crate::marks::{self, SMALL, Tone};
use crate::mode::http;
use crate::{md, moves, time};

#[component]
pub fn Item() -> impl IntoView {
    let app = use_app();
    // What the cursor is on, which a filter or a folded group can take off the item in the URL.
    let id = Memo::new(move |_| app.at());
    let row = Memo::new(move |_| app.row_of(id.get()?));
    let detail = Memo::new(move |_| app.detail(id.get()?));
    // Another item starts at its top; a refetch leaves the scroll alone.
    Effect::new(move || {
        id.track();
        crate::dom::to_top("item");
    });
    let name = move || row.with(|r| r.as_ref().map(|r| r.title.clone()));
    view! {
        <section
            id="item"
            tabindex="-1"
            aria-label=name
            class:focus=move || app.pane.get() == Pane::Item
        >
            {move || match app.sel.get() {
                Some(Sel::Fold(s)) => Some(folded(app, s)),
                _ => None,
            }}
            {move || row.get().map(|r| top(app, &r))}
            {move || detail.get().and_then(|d| rulings(&d))}
            {move || row.get().map(|r| evidence(app, &r))}
            {move || detail.get().map(|d| texts(app, &d))}
            {move || row.get().map(|r| links(&r))}
        </section>
    }
}

fn top(app: App, r: &Arc<Row>) -> impl IntoView + use<> {
    let key = r.key.clone().unwrap_or_else(|| format!("#{}", r.id));
    let key = match r.url.as_deref().and_then(http) {
        Some(url) => view! {
            <a class="key" href=url.to_string() target="_blank" rel="noopener" tabindex="-1" title=tip(Act::Browse)>
                {key}
            </a>
        }
        .into_any(),
        None => view! { <span class="key">{key}</span> }.into_any(),
    };
    view! {
        <header>
            <span class="gutter">{ic(icons::kind(&r.kind), &r.kind)}</span>
            <div>
                <h1>{key} " " {r.title.clone()}</h1>
                {facts(app, r)}
            </div>
        </header>
        {moves_list(app, r)}
    }
}

fn evidence(app: App, r: &Arc<Row>) -> impl IntoView + use<> {
    view! { {prs(r)} {occurrences(app, r)} }
}

/// What a folded group holds, by sign and in words.
fn folded(app: App, s: Section) -> AnyView {
    app.view.with(|v| {
        let rows: Vec<&Arc<Row>> = (v.iter().flat_map(|v| &v.rows))
            .filter(|r| section(r) == s)
            .collect();
        let all: Vec<_> = (held(s, &rows).into_iter())
            .map(|(i, t, n)| {
                view! {
                    <div class="ln">
                        <span class="gutter">{ic(i, &t)}</span>
                        <span class="num">{n}</span>
                        <span>{t}</span>
                    </div>
                }
            })
            .collect();
        view! { <div class="sec first">{all}</div> }.into_any()
    })
}

fn facts(app: App, r: &Row) -> impl IntoView + use<> {
    let fact = |act: Act, icon: Icon, text: String| {
        let run = move |_| app.run(act, keys::of(act).keys[0]);
        view! {
            <button tabindex="-1" title=tip(act) on:click=run>{ic(icon, tip(act))} {text}</button>
        }
    };
    let phase = r
        .phase
        .map(|p| fact(Act::Status, icons::phase(p), p.name().into()));
    let priority = (r.priority).map(|p| fact(Act::Priority, icons::priority(p), p.name().into()));
    let who = (r.key.is_some()).then(|| {
        let who = r.assignee.as_ref().map_or("Unassigned", |p| &p.name);
        fact(Act::Assign, icons::PERSON, who.into())
    });
    let waiting = r.waiting.as_ref().map(|w| {
        let on = w.on.as_deref().unwrap_or_default();
        let until = w
            .until
            .as_ref()
            .map_or(String::new(), |u| format!(" until {u}"));
        fact(Act::Hold, icons::WAIT, format!("{on}{until}").trim().into())
    });
    let closed = r.closed.as_ref().map(|c| {
        let to = c.to.as_ref().map_or(String::new(), |t| format!(", {t}"));
        let at =
            c.at.as_deref()
                .map_or(String::new(), |t| format!(", {}", time::stamp_of(t)));
        let text = format!("{}{to}{at}", c.outcome.name());
        fact(Act::Close, icons::outcome(c.outcome), text)
    });
    let slug = app.slug();
    let parent = r.parent.as_ref().map(|p| {
        let epic = app.view.with_untracked(|v| {
            let rows = &v.as_ref()?.rows;
            (rows.iter())
                .find(|r| r.key.as_deref() == Some(&p.key))
                .map(|r| r.id)
        });
        let title = format!("epic {}", p.key);
        let text = view! { {ic(icons::EPIC, &title)} {p.title.clone()} };
        match epic {
            Some(id) => {
                let item = Some(id);
                let place = Place { slug, item };
                let open = app.follow(place.clone());
                view! { <a href=place.path() tabindex="-1" title=title on:click=open>{text}</a> }
                    .into_any()
            }
            None => view! { <span title=title>{text}</span> }.into_any(),
        }
    });
    let signals: Vec<_> = (r.signals.iter())
        .map(|s| {
            let (icon, class, state) = match s.state {
                SignalState::Ok => (icons::PASS, "", "ok"),
                SignalState::Busy => (icons::RUNNING, "agent", "busy"),
                SignalState::Bad => (icons::FAIL, "bad", "bad"),
            };
            let title = format!("{}: {state}", s.name);
            let text = view! { {ic(icon, &title)} {s.name.clone()} };
            match s.url.as_deref().and_then(http) {
                Some(u) => view! {
                    <a class=class href=u.to_string() target="_blank" rel="noopener" tabindex="-1" title=title>
                        {text}
                    </a>
                }
                .into_any(),
                None => view! { <span class=class title=title>{text}</span> }.into_any(),
            }
        })
        .collect();
    let claim = r.claim.as_ref().map(|c| {
        let beat = c.beat.clone();
        view! {
            <span class="claim" class:agent=!c.stale title=tip(Act::Release)>
                {ring(app, c)} <span>{c.actor.clone()}</span> <span class="place">{c.place.clone()}</span>
                <span class="place">{move || time::ago(app.now.get(), &beat)}</span>
            </span>
        }
    });
    view! {
        <div class="facts">
            {phase} {priority} {who} {claim} {closed} {waiting} {parent} {signals}
        </div>
    }
}

// ---- moves ----

fn moves_list(app: App, r: &Arc<Row>) -> impl IntoView + use<> {
    let all: Vec<_> = (r.next.iter())
        .filter(|n| !matches!(n.verb, Verb::Working | Verb::Queued | Verb::Closed))
        .map(|n| {
            let words = moves::of(r, n).words;
            let since = n.since.clone();
            let age = move || {
                since.as_deref().map(|s| time::ago(app.now.get(), s)).unwrap_or_default()
            };
            let inner = view! {
                <span class=cell(n)>{ic(icons::verb(n.verb), format!("{} turn", n.turn.words()))}</span>
                <span class="verb">{n.verb.words()}</span>
                <span class="on-what">{on_what(r, n)}</span>
                <span class="age">{age}</span>
            };
            if n.turn == Turn::You {
                let (row, n) = (r.clone(), n.clone());
                let stop = format!("move {}", n.verb.words());
                let press = move |_| app.make(&row, &n);
                view! {
                    <button class="ln move" data-stop=stop tabindex="-1" title=words on:click=press>
                        {inner}
                    </button>
                }
                .into_any()
            } else {
                view! { <div class="ln move still" title=words>{inner}</div> }.into_any()
            }
        })
        .collect();
    // Disagreements brd can't settle, beyond those a move already names.
    let unsettled: Vec<_> = (r.drift.iter())
        .filter(|d| d.fix.is_none() && d.field == "ticket")
        .map(|d| {
            let title = format!("{}: {} → {}", d.field, d.have, d.want);
            view! {
                <div class="ln move still" title=title>
                    <span class="turn">{ic(icons::CONFLICT, "docs and Jira disagree")}</span>
                    <span class="verb">{d.field.clone()}</span>
                    <span class="on-what">
                        <span class="text">{format!("{} → {}", d.have, d.want)}</span>
                    </span>
                </div>
            }
        })
        .collect();
    (!all.is_empty() || !unsettled.is_empty())
        .then(|| view! { <div class="sec moves">{all} {unsettled}</div> })
}

/// The PRs, fields, doc or person a move is on. PRs by name: the list below has their titles.
fn on_what(r: &Row, n: &Next) -> AnyView {
    let mut repos: Vec<(&str, Vec<String>)> = vec![];
    for p in r.prs.iter().filter(|p| p.next == Some(n.verb)) {
        let number = format!("#{}", p.pr.number);
        match repos.iter_mut().find(|(r, _)| *r == p.pr.repo) {
            Some((_, all)) => all.push(number),
            None => repos.push((&p.pr.repo, vec![number])),
        }
    }
    if !repos.is_empty() {
        return (repos.into_iter())
            .map(|(repo, all)| {
                view! { <span class="repo">{repo.to_string()}</span> <b>{all.join(" ")}</b> }
            })
            .collect::<Vec<_>>()
            .into_any();
    }
    let text =
        |t: String| view! { <span class="text" title=t.clone()>{t.clone()}</span> }.into_any();
    match n.verb {
        Verb::Sync => (r.drift.iter())
            .filter(|d| d.fix.is_some())
            .map(|d| {
                view! {
                    <span class="field">{d.field.clone()}</span>
                    {change(&d.field, &d.have, &d.want)}
                }
            })
            .collect::<Vec<_>>()
            .into_any(),
        Verb::Retry => moves::failed(r)
            .map(|o| {
                let to = match &o.write {
                    Write::Description(_) | Write::Comment(_) => String::new(),
                    w => w.text(),
                };
                let why = o.error.clone().unwrap_or_default();
                view! {
                    <span class="field">{o.write.field()}</span>
                    <b>{to}</b>
                    <span class="bad text" title=why.clone()>{why.clone()}</span>
                }
            })
            .collect::<Vec<_>>()
            .into_any(),
        Verb::Answer if moves::open_ask(r).is_some() => text(
            moves::open_ask(r)
                .map(|a| a.question.clone())
                .unwrap_or_default(),
        ),
        Verb::Check => Outcome::parse(n.target.as_deref().unwrap_or_default())
            .map(Outcome::name)
            .into_any(),
        _ => {
            let on = n.target.as_deref().unwrap_or_default();
            text(match n.count {
                0 | 1 => on.to_string(),
                c => format!("{on} +{}", c - 1),
            })
        }
    }
}

/// The questions the doc leaves open, in its words.
fn rulings(d: &Detail) -> Option<impl IntoView + use<>> {
    let doc = d.doc.as_ref().filter(|d| !d.rulings.is_empty())?;
    let all: Vec<_> = (doc.rulings.iter())
        .map(|q| {
            view! {
                <div class="block">
                    <span class="gutter">{ic(icons::ANSWER, "a ruling the doc leaves open")}</span>
                    <div class="prose" inner_html=md::html(q, false)></div>
                </div>
            }
        })
        .collect();
    Some(view! { <div class="sec rulings">{all}</div> })
}

// ---- pull requests ----

fn drawing((w, h, s): (f64, f64, String), says: &'static str) -> impl IntoView {
    view! {
        <svg
            class="marks chart"
            viewBox=format!("0 0 {w:.0} {h}")
            style=format!("width:{w:.0}px")
            role="img"
            aria-label=says
            inner_html=s
        ></svg>
    }
}

fn prs(r: &Row) -> impl IntoView + use<> {
    if r.prs.is_empty() {
        return None;
    }
    let mut all = vec![];
    for repo in marks::stacks(r) {
        let mut first = true;
        for stack in repo {
            for (i, p) in stack.iter().enumerate() {
                all.push(pr(r, p, i > 0, i + 1 < stack.len(), first));
                first = false;
            }
        }
    }
    let landed: Vec<_> = marks::past(r)
        .into_iter()
        .map(|p| {
            let dropped = p.pr.state != PrState::Merged;
            let title = format!("{} ({})", p.pr.title, marks::say(p));
            view! {
                <a class:dropped=dropped href=p.pr.url.clone() target="_blank" rel="noopener" tabindex="-1" title=title>
                    {p.pr.id().short()}
                </a>
            }
        })
        .collect();
    let landed = (!landed.is_empty()).then(|| {
        view! {
            <div class="ln landed">
                <span class="gutter">{ic(icons::MERGE, "landed")}</span>
                <span class="flow">{landed}</span>
            </div>
        }
    });
    Some(view! { <div class="sec prs">{all} {landed}</div> })
}

/// `under` stands on the PR of the line above; `more` carries the one below.
fn pr(r: &Row, p: &RowPr, under: bool, more: bool, first: bool) -> impl IntoView + use<> {
    let tone = marks::tone(p, r);
    let ground = match (under, more) {
        (true, true) => "M16.5 -6V24M16.5 19.5H33",
        (true, false) => "M16.5 -6V19.5H33",
        (false, true) => "M33 19.5H16.5V24",
        (false, false) => "M22 19.5H33",
    };
    let bar = marks::bar(p, 24.0, 19.0, &SMALL, tone);
    let rail = format!(r#"{bar}<path class="ground" d="{ground}"/>"#);
    let sign = |icon: Icon, title: String| ic(icon, title);
    let ci = match p.pr.ci {
        Ci::None => None,
        Ci::Pending => Some(("", icons::RUNNING, "CI running")),
        Ci::Pass => Some(("", icons::PASS, "CI green")),
        Ci::Fail => Some(("bad", icons::FAIL, "CI failing")),
    };
    let ci = ci.map(|(class, i, t)| view! { <span class=class>{sign(i, t.into())}</span> });
    let review = match (p.pr.state, p.pr.review) {
        (PrState::Draft, _) => Some((icons::FINISH, "draft".to_string())),
        (_, Review::None) => None,
        (_, Review::Required) if p.pr.requested.is_empty() => {
            Some((icons::REVIEW, "needs a review, nobody asked".into()))
        }
        (_, Review::Required) => Some((
            icons::REVIEW,
            format!("asked: {}", p.pr.requested.join(", ")),
        )),
        (_, Review::Changes) => Some((icons::CHANGES, "changes requested".into())),
        (_, Review::Approved) => Some((
            icons::APPROVED,
            format!("approved by {}", p.pr.reviewers.join(", ")),
        )),
    };
    let conflict = (p.pr.conflict).then(|| sign(icons::CONFLICT, "conflicts with its base".into()));
    let threads = (p.pr.threads > 0).then(|| {
        let n = p.pr.threads;
        view! { <span class="threads">{ic(icons::THREAD, format!("{n} open threads"))}<span>{n}</span></span> }
    });
    let base = (!p.pr.on_default && p.stacked_on.is_none()).then(|| {
        view! { <span class="base" title=format!("onto {}", p.pr.base)>{p.pr.base.clone()}</span> }
    });
    let title = format!(
        "{}: {}, +{} −{}",
        p.pr.id().short(),
        marks::say(p),
        p.pr.additions,
        p.pr.deletions
    );
    view! {
        <a
            class=format!("ln pr {}", tone.class())
            data-stop=p.pr.url.clone()
            href=p.pr.url.clone()
            target="_blank"
            rel="noopener"
            tabindex="-1"
            title=title
        >
            <svg class="marks rail" width="44" height="24" inner_html=rail></svg>
            <span class="num" class:yours=tone == Tone::You>{p.pr.number}</span>
            <span class="pr-title">{p.pr.bare_title().to_string()}</span>
            {base}
            {first.then(|| view! { <span class="repo">{p.pr.repo.clone()}</span> })}
            {threads}
            <span class="sign">{conflict}</span>
            <span class="sign">{ci}</span>
            <span class="sign">{review.map(|(i, t)| sign(i, t))}</span>
        </a>
    }
}

// ---- on call ----

fn occurrences(app: App, r: &Arc<Row>) -> impl IntoView + use<> {
    if r.seen.is_empty() && r.sentry.is_empty() {
        return None;
    }
    let row = r.clone();
    let minute = Memo::new(move |_| (app.now.get() / 60_000.0).floor());
    let chart = move || {
        marks::time_chart(&row, minute.get() * 60_000.0).map(|c| {
            drawing(
                c,
                "When it happened and was discussed; the past is closer together",
            )
        })
    };
    let seen: Vec<_> = (r.seen.iter())
        .map(|o| {
            view! {
                <div class="ln seen">
                    <span class="gutter">{ic(icons::SEEN, "seen")}</span>
                    <span class="when">{o.at.as_deref().map(time::stamp_of)}</span>
                    <span class="place">{o.place.clone()}</span>
                    <span class="text" title=o.text.clone()>{o.text.clone()}</span>
                </div>
            }
        })
        .collect();
    let sentry: Vec<_> = (r.sentry.iter())
        .map(|s| {
            let last = s.last_seen.clone();
            let title = format!(
                "{}, {}: first {}, last {}",
                s.title,
                s.status,
                time::stamp_of(&s.first_seen),
                time::stamp_of(&s.last_seen)
            );
            view! {
                <a class="ln seen" data-stop=s.url.clone() href=s.url.clone() target="_blank" rel="noopener" tabindex="-1" title=title>
                    <span class="gutter">{ic(icons::SENTRY, "Sentry issue")}</span>
                    <span class="issue">{s.id.clone()}</span>
                    <span class="place">{format!("{}×", s.count)}</span>
                    <span class="text">{s.title.clone()}</span>
                    <span class="age">{move || time::ago(app.now.get(), &last)}</span>
                </a>
            }
        })
        .collect();
    Some(view! { <div class="sec">{chart} {seen} {sentry}</div> })
}

// ---- texts, from the detail ----

fn block(icon: Icon, title: &str, body: impl IntoView + 'static) -> AnyView {
    let icon = ic(icon, title);
    view! {
        <div class="sec block">
            <span class="gutter">{icon}</span>
            <div class="prose">{body.into_any()}</div>
        </div>
    }
    .into_any()
}

fn prose(s: &str, breaks: bool) -> impl IntoView + use<> {
    view! { <div inner_html=md::html(s, breaks)></div> }
}

fn doc(doc: &Doc) -> impl IntoView + use<> {
    let path = match doc.url.as_deref().and_then(http) {
        Some(u) => view! {
            <a class="path" data-stop="doc" href=u.to_string() target="_blank" rel="noopener" tabindex="-1" title=tip(Act::GoDoc)>
                {doc.path.clone()}
            </a>
        }
        .into_any(),
        None => view! { <span class="path">{doc.path.clone()}</span> }.into_any(),
    };
    let labelled = |label: &str, text: &str| {
        (!text.trim().is_empty()).then(|| {
            let html = md::html(&format!("**{label}** {text}"), false);
            view! { <div class="status" inner_html=html></div> }
        })
    };
    view! {
        {path} {prose(&doc.lede, false)} {labelled("Status", &doc.status)}
        {labelled("Next", &doc.next)}
    }
}

fn texts(app: App, d: &Arc<Detail>) -> impl IntoView + use<> {
    let r = &d.row;
    let track = d
        .doc
        .as_ref()
        .map(|x| block(icons::DOC, "track doc", doc(x)));
    let brief = (!r.brief.trim().is_empty()).then(|| {
        let text = prose(&r.brief, true);
        // From before briefs were brief: the start of it, and the rest once it has the focus.
        if r.brief.chars().count() > BRIEF_MAX {
            let long = view! { <div class="long" data-stop="brief" tabindex="-1">{text}</div> };
            block(icons::TEXT, "brief", long)
        } else {
            block(icons::TEXT, "brief", text)
        }
    });
    let description = (d.doc.is_none() && !d.description.trim().is_empty()).then(|| {
        block(
            icons::JIRA,
            "ticket description",
            prose(&d.description, true),
        )
    });
    let answered: Vec<_> = (r.asks.iter())
        .filter_map(|a| {
            let said = a.answer.clone()?;
            let at = a
                .answered_at
                .as_deref()
                .map(time::stamp_of)
                .unwrap_or_default();
            Some(view! {
                <div class="ln answered" title=format!("asked by {}, answered {at}", a.by)>
                    <span class="gutter">{ic(icons::ANSWER, "answered")}</span>
                    <span class="text">{a.question.clone()}</span>
                    <b>{said}</b>
                </div>
            })
        })
        .collect();
    let answered = (!answered.is_empty()).then(|| view! { <div class="sec">{answered}</div> });
    let comments: Vec<_> = (d.comments.iter())
        .map(|c| {
            let body = view! {
                <span class="path">{c.author.clone()} " " {time::stamp_of(&c.at)}</span>
                {prose(&c.body, true)}
            };
            block(icons::THREAD, "comment", body)
        })
        .collect();
    let activity = d.activity.first().map(|last| {
        let last = last.at.clone();
        let n = d.activity.len();
        let show = move |_| app.beside.set(Some(Beside::Activity));
        view! {
            <div class="sec">
                <button class="ln" data-stop="activity" tabindex="-1" title=format!("activity: {}", tip(Act::Side)) on:click=show>
                    <span class="gutter">{ic(icons::CLOCK, "activity")}</span>
                    <span class="place">{format!("{n} {}", if n == 1 { "change" } else { "changes" })}</span>
                    <span class="age">{move || time::ago(app.now.get(), &last)}</span>
                </button>
            </div>
        }
    });
    view! { {track} {brief} {description} {answered} {comments} {activity} }
}

fn links(r: &Row) -> impl IntoView + use<> {
    // Its own ticket, PRs and Sentry issues are above already.
    let shown = |l: &&Link| match l.kind.as_str() {
        "jira" => r.key.as_deref() != Some(&l.short_text()),
        "github_pr" => !r.prs.iter().any(|p| p.pr.id().short() == l.short_text()),
        "sentry" => !r.sentry.iter().any(|s| s.id == l.short_text()),
        _ => true,
    };
    let all: Vec<_> = (r.links.iter().filter(shown))
        .filter_map(|l| {
            let url = http(&l.url)?.to_string();
            let ts = l.reference.get("ts").and_then(|t| t.as_str()?.parse::<f64>().ok());
            let text = l.label.clone().filter(|t| !t.is_empty());
            Some(view! {
                <a class="link" data-stop=url.clone() href=url target="_blank" rel="noopener" tabindex="-1" title=l.text()>
                    {ic(icons::link(&l.kind), &l.kind)}
                    <span class="text">{text.unwrap_or_else(|| l.short_text())}</span>
                    <span class="age">{ts.map(|t| time::stamp(t * 1000.0))}</span>
                </a>
            })
        })
        .collect();
    (!all.is_empty()).then(|| view! { <div class="sec links">{all}</div> })
}
