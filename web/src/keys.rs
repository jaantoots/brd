//! Every key, once: what it is called, when it applies and what it does. Key handling, `:`, the
//! keyboard map and tooltips all read this table.

use brd_model::*;

use crate::groups::{Section, section};
use crate::moves;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Act {
    Move,
    MoveSeen,
    Yours,
    Choose,
    Reply,
    Status,
    Assign,
    Priority,
    Comment,
    Ticket,
    Hold,
    Close,
    Ack,
    Diff,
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
    Queue,
    Aside,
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

/// Space with Shift, which the browser calls a space too.
pub const SHIFT_SPACE: &str = "S- ";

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
    [" "] Move "move" "make your move" |c| row(c, moves::mine);
    ["S- "] MoveSeen "move, seen" "make your move and mark the row seen" |c| row(c, moves::mine);
    ["."] Yours "next yours" "your next item, from anywhere" always;
    ["1" "2" "3" "4" "5" "6" "7" "8" "9"] Choose "answer" "answer the question with an option"
        |c| row(c, |r| moves::open_ask(r).is_some_and(|a| !a.options.is_empty()));
    ["i"] Reply "reply" "answer the question in words" |c| row(c, |r| moves::open_ask(r).is_some());
    ["s"] Status "status" "set the ticket's status" ticket;
    ["a"] Assign "assign" "assign the ticket" ticket;
    ["p"] Priority "priority" "set the priority, in the doc and on the ticket"
        |c| row(c, |r| r.key.is_some() || r.stage.is_some());
    ["c"] Comment "comment" "comment on the ticket" ticket;
    ["t"] Ticket "ticket" "create its ticket in Jira; shown first"
        |c| row(c, |r| r.key.is_none() && r.kind != "pr") && c.jira.is_some_and(|j| j.project.is_some());
    ["w"] Hold "wait" "wait on someone, or until a date" |c| row(c, |r| !over(r));
    ["x"] Close "close" "close with an outcome, or reopen"
        |c| row(c, |r| c.local || r.kind == "local" || r.key.is_none() && r.next.iter().any(|n| n.verb == Verb::CloseOut));
    ["e"] Ack "seen" "mark seen: quiet until something changes" |c| row(c, |r| section(r) != Section::Aside);
    ["="] Diff "diff" "what the doc changes in Jira; again to write it"
        |c| row(c, |r| r.key.is_some() && (r.stage.is_some() || r.drift.iter().any(|d| d.fix.is_some())));
    ["z"] Undo "undo" "undo the last change" |c| c.undo;
    ["u"] Release "release" "release the agent's claim" |c| row(c, |r| r.claim.is_some());
    ["d"] Drop "drop" "drop the write Jira refused" |c| row(c, |r| moves::failed(r).next().is_some());
    ["n"] New "new" "new local item" always;
    ["E"] Edit "edit" "edit a local item's title and brief" |c| row(c, |r| r.kind == "local");
    ["L"] Link "link" "add a link to the item" item;
    ["y"] CopyKey "copy" "copy the key" item;
    ["Y"] CopyUrl "copy url" "copy the link" |c| row(c, |r| url_of(r).is_some());
    ["o"] Browse "browse" "open the ticket, doc or first link" |c| row(c, |r| url_of(r).is_some());
    ["g"] Go "go…" "go to: g top, p PR, d doc, s Sentry" always;
    ["g p"] GoPr "go pr" "open the PR, or choose which" |c| row(c, |r| !r.prs.is_empty());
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
    ["v"] Epics "by epic" "group by epic or by turn" always;
    ["f"] Queue "queue" "unfold the queue" always;
    ["F"] Aside "closed" "unfold closed and set aside" always;
    ["/"] Filter "filter" "filter: words, turn: is: who: repo:" always;
    [":"] Command "command" "run a command by name" always;
    ["?"] Keys "keys" "this map" always;
};

fn over(r: &Row) -> bool {
    r.closed.is_some() || r.phase.is_some_and(Phase::closed)
}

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
        SHIFT_SPACE => "⇧space",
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
        ("r", ""),
        ("t", ""),
        ("y", "Y"),
        ("u", ""),
        ("i", ""),
        ("o", ""),
        ("p", ""),
        ("[", ""),
        ("]", ""),
    ],
    &[
        ("Enter", ""),
        ("a", ""),
        ("s", ""),
        ("d", ""),
        ("f", "F"),
        ("g", "G"),
        ("h", ""),
        ("j", "J"),
        ("k", "K"),
        ("l", "L"),
        ("", ":"),
    ],
    &[
        (" ", SHIFT_SPACE),
        ("z", ""),
        ("x", ""),
        ("c", ""),
        ("v", ""),
        ("b", ""),
        ("n", ""),
        ("", ""),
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
            assert!(!["move", "seen", "answer"].contains(&k.name));
        }
        assert!(!Act::Move.repeats() && !Act::Ack.repeats() && Act::Down.repeats());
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
