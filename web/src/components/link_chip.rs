use brd_model::Link;
use leptos::either::Either;
use leptos::prelude::*;

use super::icons::brand_icon;

pub fn kind_title(kind: &str) -> &'static str {
    match kind {
        "slack" => "Slack",
        "jira" => "Jira",
        "github_pr" => "GitHub PR",
        "sentry" => "Sentry",
        _ => "Link",
    }
}

#[component]
pub fn KindBadge(#[prop(into)] kind: String) -> impl IntoView {
    let icon = match brand_icon(&kind) {
        Some((view_box, d)) => Either::Left(view! {
            <svg viewBox=view_box aria-hidden="true">
                <path d=d />
            </svg>
        }),
        None => Either::Right("↗"),
    };
    view! {
        <span class=format!("kind-badge k-{kind}") title=kind_title(&kind)>
            {icon}
        </span>
    }
}

/// Compact link chip for cards. Clicking opens the target without opening the card.
#[component]
pub fn LinkChip(link: Link) -> impl IntoView {
    let title = format!("{}: {}", kind_title(&link.kind), link.text());
    let text = link.short_text();
    let class = format!("chip k-{}", link.kind);
    view! {
        <a
            class=class
            href=link.url
            target="_blank"
            rel="noopener noreferrer"
            title=title
            on:click=|e| e.stop_propagation()
            draggable="false"
        >
            <KindBadge kind=link.kind />
            <span class="chip-text">{text}</span>
        </a>
    }
}
