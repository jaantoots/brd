//! The second panel: what the doc would change in Jira, or what happened to the item.

use std::sync::Arc;

use brd_model::words::{self, Side as In};
use brd_model::*;
use leptos::prelude::*;
use serde_json::Value;

use crate::act::changes;
use crate::app::{App, Beside, Pane, use_app};
use crate::icons::{self, ic};
use crate::keys::{Act, tip};
use crate::list::change;
use crate::{facts, time};

#[component]
pub fn Side() -> impl IntoView {
    let app = use_app();
    let id = Memo::new(move |_| app.at());
    let detail = Memo::new(move |_| app.detail(id.get()?));
    let label = move || match app.beside.get() {
        Some(Beside::Activity) => "Activity",
        _ => "What the doc changes in Jira",
    };
    view! {
        <section
            id="side"
            tabindex="-1"
            aria-label=label
            class:focus=move || app.pane.get() == Pane::Side
        >
            {move || {
                let d = detail.get()?;
                Some(match app.beside.get()? {
                    Beside::Diff => diff(app, &d).into_any(),
                    Beside::Activity => activity(app, &d).into_any(),
                })
            }}
        </section>
    }
}

fn diff(app: App, d: &Arc<Detail>) -> impl IntoView + use<> {
    let id = d.row.id;
    let fields: Vec<_> = facts::fields(&d.row)
        .map(|f| {
            view! {
                <div class="ln">
                    <span class="gutter"></span>
                    {change(&f.field, &f.have, &f.want)}
                    <span class="text rule-of">{f.rule.clone()}</span>
                </div>
            }
        })
        .collect();
    let text = d.projection.as_ref().filter(|p| changes(p));
    let same = fields.is_empty() && text.is_none();
    let (some_fields, some_text) = (!fields.is_empty(), text.is_some_and(|p| !p.unpushed));
    let says = move || match (some_fields, some_text) {
        (false, false) if same => "Jira says what the doc does",
        (false, false) => "The doc isn't pushed yet",
        _ if app.armed.get() => "Replace it anyway",
        (true, false) => "Write the fields",
        (false, true) => "Write the description",
        (true, true) => "Write the fields and the description",
    };
    let note = text.and_then(|p| match (p.unpushed, p.edited) {
        (true, _) => Some("The description waits until the doc is pushed, as its links go there."),
        (_, true) => Some("This description was written in Jira, not by brd. Writing replaces it."),
        _ => None,
    });
    let note = note.map(|n| view! { <p class="bad">{n}</p> });
    let key = if !some_fields && !some_text {
        view! { <span class="gutter">{same.then(|| ic(icons::PASS, "the same"))}</span> }.into_any()
    } else {
        let write = move |_| app.diff(id);
        view! {
            <button class="turn press" tabindex="-1" title=tip(Act::Diff) on:click=write>
                <kbd>"="</kbd>
            </button>
        }
        .into_any()
    };
    view! {
        <header>
            {key} <div>
                <h2 class:bad=move || app.armed.get()>{says}</h2>
                <div class="facts">
                    <span>
                        {ic(icons::DOC, "from the doc")} {d.doc.as_ref().map(|d| d.path.clone())}
                    </span>
                    <span>{ic(icons::JIRA, "to the ticket")} {d.row.key.clone()}</span>
                </div>
                {note}
            </div>
        </header>
        {some_fields.then(|| view! { <div class="sec">{fields}</div> })}
        {text.map(|p| view! { <div class="sec diff">{both(p)}</div> })}
    }
}

/// Both texts in one. Link targets shrink to an arrow, with the address on hover.
fn both(p: &Projection) -> impl IntoView + use<> {
    let plain = |s: &str| words::plain(&derive::unpinned(s));
    (words::diff(&plain(&p.have), &plain(&p.want)).into_iter())
        .map(|(side, s)| {
            let body = unlinked(&s);
            match side {
                In::Both => view! { <span>{body}</span> }.into_any(),
                In::Old => view! { <del>{body}</del> }.into_any(),
                In::New => view! { <ins>{body}</ins> }.into_any(),
            }
        })
        .collect::<Vec<_>>()
}

fn unlinked(s: &str) -> Vec<AnyView> {
    let mut out = vec![];
    let mut rest = s;
    while let Some(i) = rest.find("](") {
        let end = rest[i..].find(')').map_or(rest.len(), |e| i + e + 1);
        let url = rest[i + 2..end].trim_end_matches(')').to_string();
        out.push(rest[..i].to_string().into_any());
        out.push(view! { <span class="href" title=url>"↗"</span> }.into_any());
        rest = &rest[end..];
    }
    out.push(rest.to_string().into_any());
    out
}

fn activity(app: App, d: &Arc<Detail>) -> impl IntoView + use<> {
    let all: Vec<_> = (d.activity.iter())
        .map(|a| {
            let at = a.at.clone();
            let changes: Vec<_> = (a.changes.iter())
                .map(|c| {
                    let what = match (&c.from, &c.to) {
                        (Value::String(a), Value::String(b)) if a.len().min(b.len()) > 60 => {
                            around(a, b).into_any()
                        }
                        (from, to) => {
                            let from = say(from);
                            let from = (!from.is_empty()).then(|| view! { <del>{from}</del> " " });
                            view! { {from} {say(to)} }.into_any()
                        }
                    };
                    let field = (c.field != a.on)
                        .then(|| view! { <span class="field">{c.field.clone()}</span> " " });
                    view! { <p>{field} {what}</p> }
                })
                .collect();
            let on = (a.on != "item").then(|| view! { <span class="field">{a.on.clone()}</span> });
            view! {
                <div class="event">
                    <span class="age" title=time::stamp_of(&a.at)>
                        {move || time::ago(app.now.get(), &at)}
                    </span>
                    <span class="by">{a.by.clone()}</span>
                    <div>{on} {changes}</div>
                </div>
            }
        })
        .collect();
    view! {
        <header>
            <span class="gutter">{ic(icons::CLOCK, "activity")}</span>
            <div>
                <h2>{d.row.name()} " " {d.row.title.clone()}</h2>
            </div>
        </header>
        <div class="sec">{all}</div>
    }
}

/// Only what changed in a long text, with a few words around it.
fn around(from: &str, to: &str) -> impl IntoView + use<> {
    const KEEP: usize = 24;
    let parts = words::diff(from, to);
    let last = parts.len().saturating_sub(1);
    (parts.into_iter().enumerate())
        .map(|(i, (side, s))| match side {
            In::Old => view! { <del>{s}</del> }.into_any(),
            In::New => view! { <ins>{s}</ins> }.into_any(),
            In::Both => {
                let chars: Vec<char> = s.chars().collect();
                let head: String = chars.iter().take(KEEP).collect();
                let tail: String = chars[chars.len().saturating_sub(KEEP)..].iter().collect();
                match (i, chars.len() > KEEP * 2) {
                    (0, true) => format!("…{tail}"),
                    (i, true) if i == last => format!("{head}…"),
                    (_, true) => format!("{head} … {tail}"),
                    _ => s,
                }
                .into_any()
            }
        })
        .collect::<Vec<_>>()
}

/// A changed value in a few words.
fn say(v: &Value) -> String {
    let s = match v {
        Value::Null => return String::new(),
        Value::String(s) if s.len() > 18 && s.ends_with('Z') => time::stamp_of(s),
        Value::String(s) => s.clone(),
        Value::Object(m) => {
            let parts: Vec<String> = m.values().map(say).filter(|s| !s.is_empty()).collect();
            parts.join(" ")
        }
        v => v.to_string(),
    };
    match s.char_indices().nth(120) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s,
    }
}
