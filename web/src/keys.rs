//! Every key, once: what it is called, when it applies and what it does. Key handling, `:`, the
//! keyboard map and tooltips all read this table.

use brd_model::*;

use crate::facts;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Act {
    Look,
    Unread,
    Choose,
    Reply,
    Status,
    Assign,
    Priority,
    Comment,
    Prompt,
    Ticket,
    Mark,
    Draft,
    Hold,
    Close,
    Hide,
    Ack,
    Diff,
    Retry,
    Undo,
    Release,
    Drop,
    New,
    Edit,
    Link,
    CopyKey,
    CopyUrl,
    Browse,
    Go,
    Code,
    AnyPr,
    GoPr,
    GoDoc,
    GoSentry,
    Top,
    Bottom,
    Down,
    Up,
    NextGroup,
    PrevGroup,
    ScrollDown,
    ScrollUp,
    Open,
    Back,
    Pane,
    Side,
    Sync,
    Boards,
    Epics,
    Ideas,
    Hidden,
    Closed,
    Filter,
    Command,
    Keys,
}

impl Act {
    /// Goes on while the key is held.
    pub fn repeats(self) -> bool {
        use Act::*;
        matches!(
            self,
            Down | Up | NextGroup | PrevGroup | ScrollDown | ScrollUp
        )
    }
}

/// What decides whether a key applies.
#[derive(Clone, Copy)]
pub struct Ctx<'a> {
    pub row: Option<&'a Row>,
    /// The board's items are its own rather than a source's.
    pub local: bool,
    pub jira: Option<&'a JiraSource>,
    pub undo: bool,
}

pub struct Key {
    /// `g p` is `g` then `p`.
    pub keys: &'static [&'static str],
    pub act: Act,
    /// In `:` and on the map.
    pub name: &'static str,
    pub words: &'static str,
    pub applies: fn(&Ctx) -> bool,
}

fn always(_: &Ctx) -> bool {
    true
}
fn row(c: &Ctx, f: impl Fn(&Row) -> bool) -> bool {
    c.row.is_some_and(f)
}
fn ticket(c: &Ctx) -> bool {
    row(c, |r| r.key.is_some())
}
fn item(c: &Ctx) -> bool {
    c.row.is_some()
}

macro_rules! keys {
    ($([$($k:literal)+] $act:ident $name:literal $words:literal $applies:expr;)*) => {
        &[$(Key {
            keys: &[$($k),+],
            act: Act::$act,
            name: $name,
            words: $words,
            applies: $applies,
        }),*]
    };
}

pub const KEYS: &[Key] = keys! {
    [" "] Look "look" "show the item, or put it away" always;
    ["."] Unread "next new" "next item that changed since you looked" always;
    ["1" "2" "3" "4" "5" "6" "7" "8" "9"] Choose "answer" "answer the question with an option"
        |c| row(c, |r| facts::open_ask(r).is_some_and(|a| !a.options.is_empty()));
    ["i"] Reply "say" "answer the question in words, or tell the agent something" item;
    ["s"] Status "status" "set the ticket's status" ticket;
    ["a"] Assign "assign" "assign the ticket" ticket;
    ["p"] Priority "priority" "set the priority, in the doc and on the ticket"
        |c| row(c, |r| r.key.is_some() || r.stage.is_some());
    ["c"] Comment "comment" "comment on the ticket" ticket;
    ["P"] Prompt "prompt" "prompt a new agent on the item, in herdr" item;
    ["t"] Ticket "ticket" "create its ticket in Jira; shown first"
        |c| row(c, |r| r.key.is_none() && r.kind != "pr" && facts::misnamed(r).is_none()) && c.jira.is_some_and(|j| j.project.is_some());
    ["m"] Mark "mark ready" "label its PRs ready for approval; shown first"
        |c| row(c, |r| facts::markable(r) != (vec![], vec![]));
    ["D"] Draft "draft" "take its PRs out of draft, or make them drafts; shown first"
        |c| row(c, |r| facts::draftable(r) != (vec![], vec![]));
    ["w"] Hold "wait" "wait on someone, or until a date" |c| row(c, |r| r.status != Status::Closed);
    ["x"] Close "close" "close with an outcome, or reopen"
        |c| row(c, |_| c.local);
    ["H"] Hide "hide" "hide until it closes, or bring back" |c| row(c, |r| r.status != Status::Closed);
    ["e"] Ack "seen" "mark seen, until something changes" |c| row(c, |r| r.unread || r.is(Is::Recurred) || r.is(Is::Untold));
    ["="] Diff "diff" "what the doc changes in Jira; again to write it"
        |c| row(c, |r| r.key.is_some() && (r.stage.is_some() || r.drift.iter().any(|d| d.fix.is_some())));
    ["R"] Retry "retry" "try the refused write again; shown first" |c| row(c, |r| facts::failed(r).next().is_some());
    ["u" "z"] Undo "undo" "undo the last change" |c| c.undo;
    ["U"] Release "release" "release the agent's claim" |c| row(c, |r| r.claim.is_some());
    ["d"] Drop "drop" "drop the refused write" |c| row(c, |r| facts::failed(r).next().is_some());
    ["n"] New "new" "new item" |c| c.local;
    ["E"] Edit "edit" "edit a local item's title and brief" |c| row(c, |r| r.kind == "local");
    ["L"] Link "link" "add a link to the item" item;
    ["y"] CopyKey "copy" "copy the key" item;
    ["Y"] CopyUrl "copy url" "copy the link" |c| row(c, |r| url_of(r).is_some());
    ["o"] Browse "browse" "open the ticket, doc or first link" |c| row(c, |r| url_of(r).is_some());
    ["C"] Code "code" "review the code of its PRs" |c| row(c, |r| !r.prs.is_empty());
    ["O"] AnyPr "any PR" "review any PR, by its URL or repo#n" always;
    ["g"] Go "go…" "go to: g top, p PR, d doc, s Sentry" always;
    ["g p"] GoPr "go pr" "open the PR on GitHub, or choose which" |c| row(c, |r| !r.prs.is_empty());
    ["g d"] GoDoc "go doc" "open the doc" |c| row(c, |r| r.stage.is_some());
    ["g s"] GoSentry "go sentry" "open the Sentry issue" |c| row(c, |r| !r.sentry.is_empty());
    ["g g" "Home"] Top "top" "first line" always;
    ["G" "End"] Bottom "bottom" "last line" always;
    ["j" "ArrowDown"] Down "down" "next line" always;
    ["k" "ArrowUp"] Up "up" "previous line" always;
    ["]"] NextGroup "group ↓" "next group" always;
    ["["] PrevGroup "group ↑" "previous group" always;
    ["J" "PageDown"] ScrollDown "scroll ↓" "scroll the panel down" always;
    ["K" "PageUp"] ScrollUp "scroll ↑" "scroll the panel up" always;
    ["Enter"] Open "open" "open the item, or a folded group" always;
    ["Escape" "h"] Back "back" "back out one step" always;
    ["Tab"] Pane "panel" "next panel" always;
    ["l"] Side "beside" "second panel: diff or activity" item;
    ["r"] Sync "refresh" "read docs, Jira and GitHub now" always;
    ["b"] Boards "board" "switch board" always;
    ["v"] Epics "by epic" "group by epic or by status" always;
    ["f"] Ideas "ideas" "unfold ideas: docs without a ticket" always;
    ["V"] Hidden "hidden" "unfold what is hidden" always;
    ["F"] Closed "closed" "unfold what is closed" always;
    ["/"] Filter "filter" "filter: words, status: stage: is: who: repo:" always;
    [":"] Command "command" "run a command by name" always;
    ["?"] Keys "keys" "this map" always;
};

pub fn url_of(r: &Row) -> Option<&str> {
    (r.url.as_deref())
        .or_else(|| r.links.first().map(|l| l.url.as_str()))
        .or_else(|| r.prs.first().map(|p| p.pr.url.as_str()))
}

pub fn find(key: &str) -> Option<&'static Key> {
    KEYS.iter().find(|k| k.keys.contains(&key))
}

pub fn of(act: Act) -> &'static Key {
    (KEYS.iter().find(|k| k.act == act)).expect("every act has a key")
}

/// `words (key)`, for a tooltip.
pub fn tip(act: Act) -> String {
    let k = of(act);
    format!("{} ({})", k.words, shown(k.keys[0]))
}

pub fn shown(key: &str) -> &str {
    match key {
        " " => "space",
        "Enter" => "⏎",
        "Escape" => "esc",
        "Tab" => "tab",
        k => k,
    }
}

/// The keyboard, a row at a time: each cap with its plain and shifted key, empty where nothing is
/// bound. The digits do one thing, so they are one cap.
pub const BOARD: [&[(&str, &str)]; 4] = [
    &[("Escape", ""), ("1", ""), ("=", "")],
    &[
        ("Tab", ""),
        ("", ""),
        ("w", ""),
        ("e", "E"),
        ("r", "R"),
        ("t", ""),
        ("y", "Y"),
        ("u", "U"),
        ("i", ""),
        ("o", "O"),
        ("p", "P"),
        ("[", ""),
        ("]", ""),
    ],
    &[
        ("Enter", ""),
        ("a", ""),
        ("s", ""),
        ("d", "D"),
        ("f", "F"),
        ("g", "G"),
        ("h", "H"),
        ("j", "J"),
        ("k", "K"),
        ("l", "L"),
        ("", ":"),
    ],
    &[
        (" ", ""),
        ("z", ""),
        ("x", ""),
        ("c", "C"),
        ("v", "V"),
        ("b", ""),
        ("n", ""),
        ("m", ""),
        ("", ""),
        (".", ""),
        ("/", "?"),
    ],
];

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn no_key_does_two_things() {
        let mut seen = HashSet::new();
        for k in KEYS.iter().flat_map(|k| k.keys) {
            assert!(seen.insert(*k), "{k} is taken twice");
        }
        let names: HashSet<_> = KEYS.iter().map(|k| k.name).collect();
        assert_eq!(names.len(), KEYS.len());
        let acts: HashSet<_> = KEYS.iter().map(|k| k.act).collect();
        assert_eq!(acts.len(), KEYS.len());
    }

    #[test]
    fn every_key_is_on_the_map() {
        let caps: HashSet<&str> = (BOARD.iter().copied().flatten())
            .flat_map(|(a, b)| [*a, *b])
            .collect();
        for k in KEYS {
            let on = k
                .keys
                .iter()
                .any(|k| caps.contains(k) || k.starts_with("g "));
            assert!(on, "{} is not on the map", k.name);
        }
    }

    #[test]
    fn every_cap_does_something() {
        for k in (BOARD.iter().copied().flatten()).flat_map(|(a, b)| [*a, *b]) {
            assert!(
                k.is_empty() || find(k).is_some(),
                "{k} is drawn and does nothing"
            );
        }
    }

    #[test]
    fn held_keys_only_move() {
        for k in KEYS.iter().filter(|k| k.act.repeats()) {
            assert!(!["seen", "answer"].contains(&k.name));
        }
        assert!(!Act::Look.repeats() && !Act::Ack.repeats() && Act::Down.repeats());
    }

    #[test]
    fn a_chord_starts_with_a_key_that_waits() {
        for k in KEYS
            .iter()
            .flat_map(|k| k.keys)
            .filter(|k| k.starts_with("g "))
        {
            let (first, _) = k.split_once(' ').unwrap();
            assert_eq!(find(first).map(|k| k.act), Some(Act::Go), "{k}");
        }
    }
}
