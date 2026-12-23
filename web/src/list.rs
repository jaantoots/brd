//! The list: one line an item, under its status.

use std::sync::Arc;

use brd_model::*;
use leptos::prelude::*;

use crate::app::{App, Pane, Place, use_app};
use crate::groups::{Line, Sel};
use crate::icons::{self, Icon, ic};
use crate::keys::{Act, tip};
use crate::{dom, facts, marks, time};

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
        Line::Head(s, n) => view! {
            <div class=format!("group {}", class_of(s)) role="presentation">
                <span class="turn">{ic(icons::group(s), s.words())}</span>
                <span>{s.words()}</span>
                <span class="n">{n}</span>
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
        let fresh = is(|r| r.unread);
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

/// The class that colours a status.
pub fn class_of(s: Status) -> &'static str {
    match s {
        Status::Approval => "review",
        Status::Progress => "progress",
        Status::Open => "open",
        Status::Todo => "todo",
        Status::Idea => "idea",
        Status::Closed => "closed",
    }
}

/// The same for a ticket's own status, which tells done from won't do.
pub fn class_of_phase(p: Phase) -> &'static str {
    match p {
        Phase::Todo => "todo",
        // Jira moves a ticket between the two by itself.
        Phase::Progress | Phase::Review => "progress",
        Phase::Done => "done",
        Phase::Wont => "wont",
    }
}

fn tone(r: &Row) -> &'static str {
    match (r.status, r.phase) {
        (Status::Approval, _) => class_of(Status::Approval),
        (_, Some(p)) => class_of_phase(p),
        (Status::Closed, None) => match &r.closed {
            Some(c) if c.outcome == Outcome::Fixed => "done",
            _ => "closed",
        },
        (s, None) => class_of(s),
    }
}

fn cells(app: App, r: &Arc<Row>) -> impl IntoView + use<> {
    let place = Place {
        slug: app.slug(),
        item: Some(r.id),
    };
    let key = match (r.kind.as_str(), &r.key, r.prs.first()) {
        ("pr", None, Some(p)) => format!("#{}", p.pr.number),
        _ => r.name(),
    };
    let since = r.updated_at.clone();
    let exactly = format!("last changed {}", time::stamp_of(&since));
    let priority = r.priority.filter(|p| *p != Priority::Medium);
    let priority = priority.map(|p| ic(icons::priority(p), format!("{} priority", p.name())));
    // What it is, when that is not the usual.
    let kind = matches!(r.kind.as_str(), "epic" | "bug").then(|| ic(icons::kind(&r.kind), &r.kind));
    let unread = r.unread.then(|| {
        let t = "changed since you looked";
        view! { <span class="new" role="img" title=t aria-label=t></span> }
    });
    view! {
        <span class="turn">{ic(icons::status(r), status_words(r))}</span>
        <a class="rest" href=place.path() tabindex="-1" on:click=app.follow(place)>
            <span class="key" title=r.name()>{key}</span>
            <span class="prio">{unread} {priority}</span>
            <span class="title" title=r.title.clone()>{kind} {r.title.clone()}</span>
            <span class="flags">{flags(r)}</span>
            <span class="strip">{strip(app, r)}</span>
            <span class="who">{who(app, r)}</span>
            <span class="age" title=exactly>
                {move || time::ago(app.now.get(), &since)}
            </span>
            <span class="notes">{notes(r)}</span>
        </a>
    }
}

fn status_words(r: &Row) -> String {
    match (&r.closed, r.phase) {
        _ if r.status == Status::Approval => r.status.words().into(),
        (Some(c), None) if r.status == Status::Closed => c.outcome.name().into(),
        (_, Some(p)) => p.name().into(),
        _ => r.status.words().into(),
    }
}

/// A write under way, or a signal that is bad.
fn flags(r: &Row) -> impl IntoView + use<> {
    let bad = (r.signals.iter())
        .find(|s| s.state == SignalState::Bad)
        .map(|s| view! { <span class="bad">{ic(icons::CONFLICT, format!("{}: bad", s.name))}</span> });
    let sending: Vec<String> = facts::sending(r).map(facts::asked).collect();
    let sending = (!sending.is_empty()).then(|| {
        let t = format!("on its way: {}", sending.join(", "));
        view! { <span class="pulse">{ic(icons::UP, t)}</span> }
    });
    view! { {bad} {sending} }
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

/// `from → to`, as signs where the field has them.
pub fn change(field: &str, from: &str, to: &str) -> impl IntoView + use<> {
    let sign = |text: &str| match icons::value(field, text) {
        Some(i) => {
            let phase = Phase::parse(text).filter(|_| field == "status");
            let class = phase.map_or("", class_of_phase);
            let i = ic(i, format!("{field} {}", text.to_lowercase()));
            view! { <span class=format!("value {class}")>{i}</span> }.into_any()
        }
        None => view! { <span>{text.to_string()}</span> }.into_any(),
    };
    let (a, b) = (sign(from), sign(to));
    view! { <span class="change">{a} <span class="to">"→"</span> {b}</span> }
}

/// The class that colours a fact: red when something failed, amber when something is unsettled.
pub fn weight(is: Is) -> &'static str {
    match is {
        Is::Refused | Is::Recurred => "bad",
        Is::Question | Is::Due | Is::Differs | Is::Moved | Is::TicketClosed => "warn",
        _ => "",
    }
}

/// The facts that the PRs' marks don't show, by sign with a few words; for a closed item, where
/// it went.
fn notes(r: &Row) -> impl IntoView + use<> {
    let went = (r.closed.as_ref().filter(|_| r.status == Status::Closed)).map(|c| {
        let link = (r.links.iter())
            .find(|l| matches!(l.kind.as_str(), "jira" | "github_pr"))
            .map(Link::short_text);
        view! { <span class="note-of">{c.to.clone().or(link)}</span> }
    });
    let text =
        |t: String| view! { <span class="text" title=t.clone()>{t.clone()}</span> }.into_any();
    let all: Vec<_> = (r
        .facts
        .iter()
        .filter(|f| !f.is.of_pr() || f.is == Is::Moved))
    .map(|f| {
        let on = f.target.clone().unwrap_or_default();
        let what = match f.is {
            Is::Question => text(facts::open_ask(r).map_or(on, |a| a.question.clone())),
            Is::Ruling if f.count > 1 => text(format!("{} rulings", f.count)),
            Is::Ruling => text("ruling".into()),
            Is::Refused => text(
                facts::failed(r)
                    .map(facts::asked)
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
            Is::Recurred => text("fired again".into()),
            Is::Differs => (r.drift.iter())
                .map(|d| match (&d.fix, d.field.as_str()) {
                    (_, "description") => {
                        ic(icons::TEXT, "the doc changed since it was pushed").into_any()
                    }
                    (Some(_), f) => change(f, &d.have, &d.want).into_any(),
                    (None, f) => text(f.into()),
                })
                .collect::<Vec<_>>()
                .into_any(),
            Is::Waiting | Is::Due => text(on),
            Is::TicketClosed => text(format!("already {on}")),
            _ => ().into_any(),
        };
        view! {
            <span class=format!("note-of {}", weight(f.is))>
                {ic(icons::fact(f.is), facts::words(r, f))} {what}
            </span>
        }
    })
    .collect();
    view! { {went} {all} }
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
            let first = facts::first_name(&p.name).to_string();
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
fn fold(app: App, s: Status) -> impl IntoView {
    let on = move || app.sel.get() == Some(Sel::Fold(s));
    let open = move || {
        app.layout.with(|l| match s {
            Status::Idea => l.ideas,
            _ => l.closed,
        })
    };
    let (act, what) = match s {
        Status::Idea => (Act::Ideas, "ideas"),
        _ => (Act::Closed, "closed"),
    };
    let sums = move || {
        app.view.with(|v| {
            let rows: Vec<&Arc<Row>> = (v.iter().flat_map(|v| &v.rows))
                .filter(|r| r.status == s)
                .collect();
            let count = rows.len();
            let sums: Vec<_> = (held(s, &rows).into_iter())
                .map(|(i, class, t, n)| {
                    view! { <span class=format!("sum {class}")>{ic(i, t)} {n}</span> }
                })
                .collect();
            view! { <span class="what">{what}</span> <span class="n">{count}</span> <span class="sums">{sums}</span> }
        })
    };
    view! {
        <button
            id=format!("fold-{s:?}")
            class=format!("row fold {}", class_of(s))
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

/// What a folded group holds: a sign, its colour, what it means, how many.
pub fn held(s: Status, rows: &[&Arc<Row>]) -> Vec<(Icon, &'static str, String, usize)> {
    let n = |f: &dyn Fn(&Row) -> bool| rows.iter().filter(|r| f(r)).count();
    let mut parts = vec![(
        icons::DOT,
        "fresh",
        "changed since you looked".into(),
        n(&|r| r.unread),
    )];
    if s == Status::Idea {
        for p in Priority::ALL {
            let count = n(&|r| r.priority == Some(p));
            parts.push((
                icons::priority(p),
                "",
                format!("{} priority", p.name()),
                count,
            ));
        }
    } else {
        let again = n(&|r| r.is(Is::Recurred));
        parts.push((icons::RECURRED, "bad", "fired again since".into(), again));
        for o in Outcome::ALL {
            let count = n(&|r| r.closed.as_ref().map(|c| c.outcome) == Some(o));
            parts.push((icons::outcome(o), "", o.name().into(), count));
        }
        for p in [Phase::Done, Phase::Wont] {
            let count = n(&|r| r.closed.is_none() && r.phase == Some(p));
            parts.push((icons::phase(p), class_of_phase(p), p.name().into(), count));
        }
        let left = n(&|r| r.is(Is::DocLeft));
        parts.push((icons::FOLD, "", "doc still there".into(), left));
    }
    parts.retain(|(.., n)| *n > 0);
    parts
}
