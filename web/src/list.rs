//! The list: one line an item, the yellow column down its left edge.

use std::sync::Arc;

use brd_model::{Write, *};
use leptos::prelude::*;

use crate::app::{App, Pane, Place, use_app};
use crate::groups::{Line, Section, Sel, section};
use crate::icons::{self, Icon, ic};
use crate::keys::{Act, tip};
use crate::{dom, marks, moves, time};

#[component]
pub fn List() -> impl IntoView {
    let app = use_app();
    Effect::new(move || {
        app.sel.track();
        app.lines.track();
        app.mode.track();
        app.map.track();
        app.place.track();
        app.beside.track();
        dom::reveal("#list .on");
    });
    let resized = window_event_listener(leptos::ev::resize, |_| dom::reveal("#list .on"));
    on_cleanup(move || resized.remove());
    let active = move || match app.sel.get() {
        Some(Sel::Item(id)) => format!("row-{id}"),
        Some(Sel::Fold(s)) => format!("fold-{s:?}"),
        None => String::new(),
    };
    let local = move || (app.view).with(|v| v.as_ref().is_some_and(|v| !v.board.sources.synced()));
    view! {
        <main
            id="list"
            role="listbox"
            tabindex="0"
            aria-label="Items"
            aria-activedescendant=active
            class:local=local
            class:focus=move || app.pane.get() == Pane::List
        >
            <For each=move || app.lines.get() key=Line::clone children=move |l| line(app, l) />
            {move || {
                let error = app.load_error.get().filter(|_| app.view.with(Option::is_none));
                error.map(|e| view! { <p class="none bad">{e}</p> })
            }}
        </main>
    }
}

fn line(app: App, l: Line) -> AnyView {
    match l {
        Line::Rule(_) => view! { <div class="rule" role="presentation"></div> }.into_any(),
        Line::Epic { key, title } => view! {
            <div class="row head ghost" role="presentation">
                <span class="turn">{ic(icons::EPIC, "epic, not on this board")}</span>
                <span class="rest">
                    <span class="key">{key}</span>
                    <span></span>
                    <span class="title">{title}</span>
                </span>
            </div>
        }
        .into_any(),
        Line::Fold(s) => fold(app, s).into_any(),
        Line::Item { id, kid, last } => item(app, id, kid, last).into_any(),
    }
}

fn item(app: App, id: i64, kid: bool, last: bool) -> impl IntoView {
    let row = Memo::new(move |_| app.row_of(id));
    let on = Memo::new(move |_| app.sel.get() == Some(Sel::Item(id)));
    let is = move |f: fn(&Row) -> bool| row.with(|r| r.as_ref().is_some_and(|r| f(r)));
    let class = move || {
        let tone = row.with(|r| r.as_ref().map_or("", |r| tone(r)));
        let head = is(|r| r.kind == "epic") && app.layout.with(|l| l.by_epic);
        let fresh = is(|r| r.unread && !r.quiet);
        let mut class = format!("row {tone}");
        for (yes, name) in [
            (on.get(), " on"),
            (kid, " kid"),
            (last, " last"),
            (head, " head"),
            (fresh, " fresh"),
        ] {
            if yes {
                class.push_str(name);
            }
        }
        class
    };
    view! {
        <div
            id=format!("row-{id}")
            class=class
            role="option"
            aria-selected=move || on.get().to_string()
        >
            {move || row.get().map(|r| cells(app, &r))}
        </div>
    }
}

fn tone(r: &Row) -> &'static str {
    match section(r) {
        Section::You => "you",
        Section::Agents => "agents",
        Section::Others => "others",
        Section::Queue | Section::Aside => "folded",
    }
}

fn cells(app: App, r: &Arc<Row>) -> impl IntoView + use<> {
    let head = r.next.first();
    let place = Place {
        slug: app.slug(),
        item: Some(r.id),
    };
    let key = match (r.kind.as_str(), &r.key, r.prs.first()) {
        ("pr", None, Some(p)) => format!("#{}", p.pr.number),
        _ => r.name(),
    };
    let since = head.and_then(|n| n.since.clone());
    let since = since.unwrap_or_else(|| r.updated_at.clone());
    let exactly = format!("since {}", time::stamp_of(&since));
    let priority = r.priority.filter(|p| *p != Priority::Medium);
    let priority = priority.map(|p| ic(icons::priority(p), format!("{} priority", p.name())));
    let unread = (r.unread && !r.quiet).then(|| {
        let t = "changed since you looked";
        view! { <span class="new" role="img" title=t aria-label=t></span> }
    });
    view! {
        {turn_cell(app, r)}
        <a class="rest" href=place.path() tabindex="-1" on:click=app.follow(place)>
            <span class="key" title=r.name()>{key}</span>
            <span class="prio">{unread} {priority}</span>
            <span class="title" title=r.title.clone()>{r.title.clone()}</span>
            <span class="flags">{flags(r)}</span>
            <span class="strip">{strip(app, r)}</span>
            <span class="who">{who(app, r)}</span>
            <span class="age" title=exactly>
                {move || time::ago(app.now.get(), &since)}
            </span>
            <span class="target">{head.map(|n| target(r, n))}</span>
        </a>
    }
}

/// Yellow when the move is yours, with the move in it; pressing it makes the move.
fn turn_cell(app: App, r: &Arc<Row>) -> AnyView {
    let Some(n) = r.next.first() else {
        return view! { <span class="turn"></span> }.into_any();
    };
    let words = moves::of(r, n).words;
    if section(r) == Section::You {
        let (row, n) = (r.clone(), n.clone());
        let icon = ic(icons::verb(n.verb), &words);
        let class = cell(&n);
        let press = move |_| {
            app.go(Some(Sel::Item(row.id)));
            app.make(&row, &n);
        };
        return view! {
            <button class=class tabindex="-1" title=words on:click=press>{icon}</button>
        }
        .into_any();
    }
    let (icon, words) = match (section(r), n.verb) {
        (Section::Aside, _) if r.quiet => {
            (icons::ASIDE, format!("set aside until it changes: {words}"))
        }
        (Section::Aside, _) => {
            let icon = match (&r.closed, r.phase) {
                (Some(c), _) => icons::outcome(c.outcome),
                (None, Some(p)) if p.closed() => icons::phase(p),
                _ => icons::CLOSED,
            };
            (icon, words)
        }
        (Section::Queue, Verb::Queued) => (icons::kind(&r.kind), format!("queued {}", r.kind)),
        (_, v) => (icons::verb(v), words),
    };
    view! { <span class="turn">{ic(icon, words)}</span> }.into_any()
}

/// How a move's cell looks: solid yellow when someone or something is held up by you, a strip of
/// it for housekeeping, blue for an agent's.
pub fn cell(n: &Next) -> &'static str {
    match n.turn {
        Turn::You if n.verb.housekeeping() => "turn mine soft",
        Turn::You => "turn mine",
        Turn::Agents => "turn agent",
        _ => "turn",
    }
}

/// What is amiss besides the headline: a write under way or refused, drift, a bad signal.
fn flags(r: &Row) -> impl IntoView + use<> {
    let headline = r.next.first().map(|n| n.verb);
    let bad = (r.signals.iter())
        .find(|s| s.state == SignalState::Bad)
        .map(|s| view! { <span class="bad">{ic(icons::CONFLICT, format!("{}: bad", s.name))}</span> });
    let failed = moves::failed(r).next().map(|o| {
        let why = o.error.as_deref().unwrap_or_default();
        let t = format!("{} not written: {why}", o.write.field());
        view! { <span class="bad">{ic(icons::CHANGES, t)}</span> }
    });
    let sending: Vec<&str> = moves::sending(r).map(|o| o.write.field()).collect();
    let sending = (!sending.is_empty()).then(|| {
        let t = format!("writing {} to Jira", sending.join(", "));
        view! { <span class="pulse">{ic(icons::UP, t)}</span> }
    });
    let drift: Vec<&str> = (r.drift.iter())
        .filter(|d| d.fix.is_some() && headline != Some(Verb::Sync))
        .map(|d| d.field.as_str())
        .collect();
    let drift =
        (!drift.is_empty()).then(|| ic(icons::SYNC, format!("Jira differs: {}", drift.join(", "))));
    view! { {bad} {failed} {sending} {drift} }
}

/// PRs, or on call, once none is open, when it happened.
fn strip(app: App, r: &Arc<Row>) -> AnyView {
    let draw = |s: String| view! { <svg class="marks" width="128" height="26" inner_html=s></svg> };
    let open = r.prs.iter().any(|p| p.pr.state.live());
    if open || r.kind != "local" || marks::events(r).is_empty() {
        return marks::strip(r).map(draw).into_any();
    }
    let r = r.clone();
    let minute = Memo::new(move |_| (app.now.get() / 60_000.0).floor());
    (move || marks::timeline(&r, minute.get() * 60_000.0).map(draw)).into_any()
}

fn more(n: u32) -> impl IntoView {
    (n > 1).then(|| view! { <span class="more">{format!("+{}", n - 1)}</span> })
}

/// `from → to`, as signs where the field has them.
pub fn change(field: &str, from: &str, to: &str) -> impl IntoView + use<> {
    let sign = |text: &str| match icons::value(field, text) {
        Some(i) => ic(i, format!("{field} {}", text.to_lowercase())).into_any(),
        None => view! { <span>{text.to_string()}</span> }.into_any(),
    };
    let (a, b) = (sign(from), sign(to));
    view! { <span class="change">{a} <span class="to">"→"</span> {b}</span> }
}

/// What the headline is on, unless the row says so already.
fn target(r: &Row, n: &Next) -> AnyView {
    let on = n.target.clone().unwrap_or_default();
    let text =
        |t: String| view! { <span class="text" title=t.clone()>{t.clone()}</span> }.into_any();
    if section(r) == Section::Aside && !r.quiet {
        let to = r.closed.as_ref().and_then(|c| c.to.clone());
        return text(to.unwrap_or_default());
    }
    match n.verb {
        Verb::Answer => text(match moves::open_ask(r) {
            Some(a) => a.question.clone(),
            None if n.count > 1 => format!("{} rulings", n.count),
            None => "a ruling".into(),
        }),
        Verb::Retry => match moves::failed(r).next() {
            Some(o) => match &o.from {
                Some(from) if !matches!(o.write, Write::Description(_)) => {
                    change(o.write.field(), &from.text(), &o.write.text()).into_any()
                }
                _ => text(o.write.field().into()),
            },
            None => text(on),
        },
        Verb::Sync => (r.drift.iter())
            .filter(|d| d.fix.is_some())
            .map(|d| match d.field.as_str() {
                "description" => ic(icons::TEXT, "the doc changed since it was pushed").into_any(),
                f => change(f, &d.have, &d.want).into_any(),
            })
            .collect::<Vec<_>>()
            .into_any(),
        Verb::Check => {
            let link = (r.links.iter())
                .find(|l| matches!(l.kind.as_str(), "jira" | "github_pr"))
                .map(|l| view! { <b>{l.short_text()}</b> });
            let sign = Outcome::parse(&on).map(|o| ic(icons::outcome(o), o.name()));
            view! { {sign} {link} }.into_any()
        }
        Verb::Theirs | Verb::Working | Verb::Queued | Verb::Held | Verb::Fold => ().into_any(),
        _ => match on.split_once('#').filter(|_| !on.contains(' ')) {
            Some((repo, _)) if r.kind == "pr" && n.count < 2 => {
                view! { <span class="repo">{repo.to_string()}</span> }.into_any()
            }
            Some((repo, number)) => view! {
                <span class="repo">{repo.to_string()}</span>
                <b>{format!("#{number}")}</b>
                {more(n.count)}
            }
            .into_any(),
            None => view! { {text(on)} {more(n.count)} }.into_any(),
        },
    }
}

/// The agent on it, with how fresh its claim is, else the assignee when that isn't you.
fn who(app: App, r: &Row) -> AnyView {
    if let Some(c) = &r.claim {
        let class = if c.stale { "claim" } else { "claim live" };
        return view! { <span class=class>{ring(app, c)}<span>{c.actor.clone()}</span></span> }
            .into_any();
    }
    match &r.assignee {
        Some(p) if !r.mine => {
            let first = moves::first_name(&p.name).to_string();
            view! { <span title=p.name.clone()>{first}</span> }.into_any()
        }
        _ => ().into_any(),
    }
}

/// A lease: full when the agent was just heard from, empty after half an hour, dashed when stale.
pub fn ring(app: App, c: &Claim) -> impl IntoView + use<> {
    let c = c.clone();
    move || {
        let now = app.now.get();
        let age = time::parse(&c.beat).map_or(0.0, |t| (now - t) / 60_000.0);
        let left = (1.0 - age / CLAIM_MINUTES as f64).clamp(0.0, 1.0) * 100.0;
        let stale = c.stale || left == 0.0;
        let title = format!(
            "{} in {}, {} {}",
            c.actor,
            c.place,
            if stale {
                "silent for"
            } else {
                "last heard from"
            },
            time::ago(now, &c.beat)
        );
        let drawn = format!(
            r#"<title>{}</title><circle class="bed" cx="8" cy="8" r="5.5"/>{}"#,
            marks::esc(&title),
            if stale {
                String::new()
            } else {
                format!(
                    r#"<circle class="arc" cx="8" cy="8" r="5.5" pathLength="100" stroke-dasharray="{left:.0} 100" transform="rotate(-90 8 8)"/>"#
                )
            }
        );
        let class = if stale { "ring stale" } else { "ring" };
        view! {
            <svg class=class viewBox="0 0 16 16" role="img" aria-label=title inner_html=drawn></svg>
        }
    }
}

/// A folded group: how many, and of what.
fn fold(app: App, s: Section) -> impl IntoView {
    let on = move || app.sel.get() == Some(Sel::Fold(s));
    let open = move || {
        app.layout.with(|l| match s {
            Section::Queue => l.queue,
            _ => l.aside,
        })
    };
    let (act, what) = match s {
        Section::Queue => (Act::Queue, "queued and held"),
        _ => (Act::Aside, "closed and set aside"),
    };
    let sums = move || {
        app.view.with(|v| {
            let rows: Vec<&Arc<Row>> = (v.iter().flat_map(|v| &v.rows))
                .filter(|r| section(r) == s)
                .collect();
            let count = rows.len();
            let sums: Vec<_> = (held(s, &rows).into_iter())
                .map(|(i, t, n)| view! { <span class="sum">{ic(i, t)} {n}</span> })
                .collect();
            view! { <span class="key">{count}</span> <span class="sums">{sums}</span> }
        })
    };
    view! {
        <button
            id=format!("fold-{s:?}")
            class="row fold"
            class:on=on
            role="option"
            aria-selected=move || on().to_string()
            aria-expanded=move || open().to_string()
            tabindex="-1"
            title=format!("{what}: {}", tip(act))
            on:click=move |_| app.fold(s)
        >
            <span class="turn">
                {move || {
                    if open() { ic(icons::DOWN, "fold").into_any() } else { ic(icons::RIGHT, "unfold").into_any() }
                }}
            </span>
            {sums}
        </button>
    }
}

/// What a folded group holds: a sign, what it means, how many.
pub fn held(s: Section, rows: &[&Arc<Row>]) -> Vec<(Icon, String, usize)> {
    let n = |f: &dyn Fn(&Row) -> bool| rows.iter().filter(|r| f(r)).count();
    let mut parts = vec![];
    if s == Section::Queue {
        let held = |r: &Row| r.next.first().is_some_and(|n| n.verb == Verb::Held);
        for p in Priority::ALL {
            let count = n(&|r| !held(r) && r.priority == Some(p));
            parts.push((icons::priority(p), format!("{} priority", p.name()), count));
        }
        let none = n(&|r| !held(r) && r.priority.is_none());
        parts.push((icons::QUEUED, "no priority".into(), none));
        parts.push((icons::HELD, "held behind a trigger".into(), n(&held)));
    } else {
        for o in Outcome::ALL {
            let count = n(&|r| !r.quiet && r.closed.as_ref().map(|c| c.outcome) == Some(o));
            parts.push((icons::outcome(o), o.name().into(), count));
        }
        for p in [Phase::Done, Phase::Wont] {
            let count = n(&|r| !r.quiet && r.closed.is_none() && r.phase == Some(p));
            parts.push((icons::phase(p), p.name().into(), count));
        }
        parts.push((
            icons::ASIDE,
            "set aside until it changes".into(),
            n(&|r| r.quiet),
        ));
    }
    parts.retain(|(_, _, n)| *n > 0);
    parts
}
