use brd_model::{ActivityEntry, Change, Column, HistoryEntry, LinkAction};
use leptos::either::Either;
use leptos::prelude::*;
use leptos_router::components::A;
use serde_json::Value;

use super::link_chip::KindBadge;
use crate::format::{Op, full_time, line_diff, rel_time};

/// A history entry, plus the item it belongs to in a board-wide feed.
#[derive(Clone)]
pub struct Row {
    entry: HistoryEntry,
    item: Option<(i64, String)>,
}

impl From<HistoryEntry> for Row {
    fn from(entry: HistoryEntry) -> Self {
        Self { entry, item: None }
    }
}

impl From<ActivityEntry> for Row {
    fn from(e: ActivityEntry) -> Self {
        Self {
            entry: e.entry,
            item: Some((e.item_id, e.item_title)),
        }
    }
}

fn show(v: &Value, field: &str, columns: &[Column]) -> String {
    match v {
        Value::Null => "∅".into(),
        Value::String(s) if s.is_empty() => "∅".into(),
        Value::String(s) if field == "status" => columns
            .iter()
            .find(|c| c.key == *s)
            .map_or_else(|| s.clone(), |c| c.name.clone()),
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "yes" } else { "no" }.into(),
        _ if field == "columns" => match serde_json::from_value::<Vec<Column>>(v.clone()) {
            Ok(cols) => cols
                .iter()
                .map(|c| {
                    let limit = c.wip_limit.map(|n| format!(" (≤{n})")).unwrap_or_default();
                    let hidden = if c.hidden { " (hidden)" } else { "" };
                    format!("{}{limit}{hidden}", c.name)
                })
                .collect::<Vec<_>>()
                .join(", "),
            Err(_) => v.to_string(),
        },
        _ => v.to_string(),
    }
}

fn text_diff(from: &str, to: &str) -> impl IntoView + use<> {
    let lines = line_diff(from, to)
        .into_iter()
        .map(|(op, text)| {
            let (class, sign) = match op {
                Op::Same => ("dl opeq", ' '),
                Op::Add => ("dl opadd", '+'),
                Op::Del => ("dl opdel", '-'),
            };
            view! { <div class=class>{format!("{sign} {text}")}</div> }
        })
        .collect_view();
    view! { <pre class="diff">{lines}</pre> }
}

fn change_row(c: &Change, columns: &[Column], created: bool) -> impl IntoView + use<> {
    let label = match c.field.as_str() {
        "note" => "status note".to_string(),
        f => f.to_string(),
    };
    let values = if matches!(c.field.as_str(), "description" | "note") {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let from = if created {
            String::new()
        } else {
            text(&c.from)
        };
        Either::Left(text_diff(&from, &text(&c.to)))
    } else {
        let from = (!created).then(|| {
            view! {
                <span class="old">{show(&c.from, &c.field, columns)}</span>
                <span class="arrow">"→"</span>
            }
        });
        Either::Right(view! {
            {from}
            <span class="new">{show(&c.to, &c.field, columns)}</span>
        })
    };
    view! {
        <div class="chg">
            <span class="chg-field">{label}</span>
            {values}
        </div>
    }
}

fn row_view(row: Row, columns: &[Column], board_slug: &str) -> impl IntoView + use<> {
    let (HistoryEntry::Item { at, actor, .. }
    | HistoryEntry::Link { at, actor, .. }
    | HistoryEntry::Board { at, actor, .. }) = &row.entry;
    let (at, actor) = (at.clone(), actor.clone());
    let item = row.item.map(|(id, title)| {
        view! {
            <A href=format!("/b/{board_slug}/i/{id}") attr:class="tl-item">
                {format!("#{id} {title}")}
            </A>
        }
    });
    let body = match row.entry {
        HistoryEntry::Link { action, link, .. } => {
            let (label, class) = match action {
                LinkAction::Added => ("added link", ""),
                LinkAction::Removed => ("removed link", "struck"),
                LinkAction::Updated => ("updated link", ""),
            };
            let text = link.text();
            Either::Left(view! {
                <div class="chg">
                    <span class="chg-field">{label}</span>
                    <a href=link.url target="_blank" rel="noopener noreferrer" class=class>
                        <KindBadge kind=link.kind />
                        " "
                        {text}
                    </a>
                </div>
            })
        }
        HistoryEntry::Item { rev, changes, .. } | HistoryEntry::Board { rev, changes, .. } => {
            let created = rev == 1;
            let is_blank = |v: &Value| matches!(v, Value::Null | Value::Bool(false)) || v == "";
            let changes = changes
                .iter()
                .filter(|c| !(created && is_blank(&c.to)))
                .map(|c| change_row(c, columns, created))
                .collect_view();
            Either::Right(view! {
                {created.then(|| view! { <div class="chg created">"created"</div> })}
                {changes}
            })
        }
    };
    view! {
        <li>
            <div class="tl-head">
                <span class="actor">{actor}</span>
                {item}
                <span class="when" title=full_time(&at)>
                    {rel_time(&at)}
                </span>
            </div>
            {body}
        </li>
    }
}

/// Reverse-chronological timeline for item, board, or board-activity history.
#[component]
pub fn History<E>(
    entries: RwSignal<Option<Vec<E>>>,
    #[prop(into)] columns: Signal<Vec<Column>>,
    #[prop(into)] board_slug: Signal<String>,
    #[prop(default = "No history")] empty: &'static str,
) -> impl IntoView
where
    E: Clone + Into<Row> + Send + Sync + 'static,
{
    let rows = move || {
        let mut rows: Vec<Row> = entries
            .get()
            .unwrap_or_default()
            .into_iter()
            .map(Into::into)
            .collect();
        if rows.is_empty() {
            return Either::Left(view! { <li class="muted">{empty}</li> });
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r.entry.txn_id()));
        let (columns, slug) = (columns.get(), board_slug.get());
        Either::Right(
            rows.into_iter()
                .map(|r| row_view(r, &columns, &slug))
                .collect_view(),
        )
    };
    view! { <ol class="timeline">{rows}</ol> }
}
