//! The list's lines: rows by status, without the epics, or under their epics, with ideas, what is hidden and what is
//! closed folded to a line each.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use brd_model::*;

/// Shown as one line until unfolded.
pub fn folds(s: Status) -> bool {
    matches!(s, Status::Idea | Status::Hidden | Status::Closed)
}

/// What the cursor can be on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sel {
    Item(i64),
    Fold(Status),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Line {
    Item {
        id: i64,
        /// Under an epic; `last` when no sibling follows.
        kid: bool,
        last: bool,
    },
    /// An epic that is not an item here.
    Epic {
        key: String,
        title: String,
    },
    /// A status and how many rows have it.
    Head(Status, usize),
    Fold(Status),
    Rule(usize),
}

impl Line {
    pub fn sel(&self) -> Option<Sel> {
        match self {
            Self::Item { id, .. } => Some(Sel::Item(*id)),
            Self::Fold(s) => Some(Sel::Fold(*s)),
            _ => None,
        }
    }
    fn item(id: i64) -> Self {
        Self::Item {
            id,
            kid: false,
            last: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layout {
    pub by_epic: bool,
    /// The groups that fold and are unfolded.
    pub open: HashSet<Status>,
}

impl Layout {
    /// Whether a row has a place here when nothing is searched for.
    pub fn lists(&self, r: &Row) -> bool {
        self.by_epic || !r.epic()
    }
}

/// The filter of each board, as typed. One that finds a row here says nothing about another board.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Filters(HashMap<String, String>);

impl Filters {
    pub fn of(&self, slug: &str) -> &str {
        self.0.get(slug).map_or("", String::as_str)
    }
    pub fn set(&mut self, slug: &str, text: String) {
        self.0.insert(slug.into(), text);
    }
}

pub fn lines(rows: &[Arc<Row>], l: &Layout, filter: &str) -> Vec<Line> {
    let filter = Filter::parse(filter);
    // A search looks everywhere, so nothing stays folded.
    let searching = !filter.is_empty();
    let open = |s| searching || !folds(s) || l.open.contains(&s);
    let rows: Vec<&Arc<Row>> = (rows.iter())
        .filter(|r| filter.matches(r) && (searching || l.lists(r)))
        .collect();
    let mut out: Vec<Line> = vec![];
    if l.by_epic {
        let shown: Vec<&Arc<Row>> = rows.iter().copied().filter(|r| open(r.status)).collect();
        by_epic(&shown, &rows, &mut out);
        for s in Status::ALL.into_iter().filter(|s| folds(*s)) {
            if !searching && rows.iter().any(|r| r.status == s) {
                rule(&mut out);
                out.push(Line::Fold(s));
            }
        }
        return out;
    }
    for s in Status::ALL {
        let of: Vec<_> = rows.iter().filter(|r| r.status == s).collect();
        if of.is_empty() {
            continue;
        }
        out.push(if folds(s) && !searching {
            Line::Fold(s)
        } else {
            Line::Head(s, of.len())
        });
        if open(s) {
            out.extend(of.iter().map(|r| Line::item(r.id)));
        }
    }
    out
}

fn rule(out: &mut Vec<Line>) {
    if !out.is_empty() {
        out.push(Line::Rule(out.len()));
    }
}

/// Epics in the order their first item comes, each with its items, then what has none.
fn by_epic(shown: &[&Arc<Row>], all: &[&Arc<Row>], out: &mut Vec<Line>) {
    // One that is hidden only heads its items, as one that isn't here does.
    let away = |r: &Row| r.status == Status::Hidden && !shown.iter().any(|s| s.id == r.id);
    let epics: HashMap<&str, &Arc<Row>> = (all.iter())
        .filter(|r| r.epic() && !away(r))
        .filter_map(|r| Some((r.key.as_deref()?, *r)))
        .collect();
    let mut order: Vec<&str> = vec![];
    let mut kids: HashMap<&str, Vec<&Arc<Row>>> = HashMap::new();
    let mut loose = vec![];
    for r in shown {
        let epic = match (&r.parent, r.kind.as_str()) {
            (Some(p), _) => p.key.as_str(),
            (None, "epic") if r.key.is_some() => r.key.as_deref().expect("checked"),
            _ => {
                loose.push(*r);
                continue;
            }
        };
        if !order.contains(&epic) {
            order.push(epic);
        }
        if r.key.as_deref() != Some(epic) {
            kids.entry(epic).or_default().push(r);
        }
    }
    for key in order {
        rule(out);
        let under = kids.remove(key).unwrap_or_default();
        match epics.get(key) {
            Some(e) => out.push(Line::item(e.id)),
            None => {
                let title = under.iter().find_map(|r| r.parent.as_ref());
                out.push(Line::Epic {
                    key: key.into(),
                    title: title.map(|p| p.title.clone()).unwrap_or_default(),
                });
            }
        }
        let n = under.len();
        out.extend(under.iter().enumerate().map(|(i, r)| Line::Item {
            id: r.id,
            kid: true,
            last: i + 1 == n,
        }));
    }
    if !loose.is_empty() {
        rule(out);
        out.extend(loose.iter().map(|r| Line::item(r.id)));
    }
}

/// The line `by` steps away, stopping at the ends.
pub fn step(lines: &[Line], at: Option<Sel>, by: isize) -> Option<Sel> {
    let stops: Vec<Sel> = lines.iter().filter_map(Line::sel).collect();
    let last = stops.len().checked_sub(1)?;
    let i = at.and_then(|s| stops.iter().position(|x| *x == s));
    Some(
        stops[match i {
            Some(i) => i.saturating_add_signed(by).min(last),
            None => 0,
        }],
    )
}

/// The first line of the next group, or of this one and then the one before.
pub fn jump(lines: &[Line], at: Option<Sel>, forward: bool) -> Option<Sel> {
    let mut heads = vec![];
    let mut fresh = true;
    for (i, l) in lines.iter().enumerate() {
        match l {
            Line::Rule(_) | Line::Head(..) => fresh = true,
            l => {
                fresh |= matches!(l, Line::Fold(_));
                if fresh && let Some(s) = l.sel().or_else(|| lines.get(i + 1)?.sel()) {
                    heads.push((i, s));
                    fresh = false;
                }
            }
        }
    }
    let here = lines
        .iter()
        .position(|l| l.sel().is_some() && l.sel() == at);
    let here = here.unwrap_or(0);
    let found = if forward {
        heads.iter().find(|(i, _)| *i > here).or(heads.last())
    } else {
        heads
            .iter()
            .rev()
            .find(|(i, _)| *i < here)
            .or(heads.first())
    };
    found.map(|(_, s)| *s)
}

/// The next item that `is` so: below the cursor, else from the top.
pub fn next_that(lines: &[Line], at: Option<Sel>, is: impl Fn(i64) -> bool) -> Option<Sel> {
    let stops: Vec<Sel> = lines.iter().filter_map(Line::sel).collect();
    let from = (stops.iter().position(|s| Some(*s) == at)).map_or(0, |i| i + 1);
    (stops[from..].iter().chain(&stops[..from]))
        .find(|s| matches!(s, Sel::Item(id) if is(*id)) && Some(**s) != at)
        .copied()
}

/// Where the cursor goes when `gone` leaves its place: the next line of the old list that is
/// still there, else the nearest one before it.
pub fn after(old: &[Line], new: &[Line], gone: Sel) -> Option<Sel> {
    let left: Vec<Sel> = new.iter().filter_map(Line::sel).collect();
    let stops: Vec<Sel> = old.iter().filter_map(Line::sel).collect();
    let at = stops.iter().position(|s| *s == gone);
    let there = |s: &&Sel| **s != gone && left.contains(s);
    let is_item = |s: &&Sel| matches!(s, Sel::Item(_));
    at.and_then(|i| {
        (stops[i + 1..].iter().filter(is_item).find(there))
            .or_else(|| stops[..i].iter().rev().filter(is_item).find(there))
            .copied()
    })
    .or_else(|| left.first().copied())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::tests::row;

    fn at(id: i64, status: Status) -> Arc<Row> {
        let mut r = row(id);
        r.status = status;
        Arc::new(r)
    }

    fn ids(lines: &[Line]) -> Vec<i64> {
        lines
            .iter()
            .filter_map(|l| match l {
                Line::Item { id, .. } => Some(*id),
                _ => None,
            })
            .collect()
    }

    fn board() -> Vec<Arc<Row>> {
        vec![
            at(1, Status::Approval),
            at(2, Status::Progress),
            at(3, Status::Progress),
            at(4, Status::Idea),
            at(5, Status::Closed),
        ]
    }

    #[test]
    fn rows_are_under_their_status_and_ideas_and_closed_fold() {
        let l = lines(&board(), &Layout::default(), "");
        assert_eq!(
            l,
            [
                Line::Head(Status::Approval, 1),
                Line::item(1),
                Line::Head(Status::Progress, 2),
                Line::item(2),
                Line::item(3),
                Line::Fold(Status::Idea),
                Line::Fold(Status::Closed)
            ]
        );
        let ideas = Layout {
            open: [Status::Idea].into(),
            ..Default::default()
        };
        assert_eq!(ids(&lines(&board(), &ideas, "")), [1, 2, 3, 4]);
    }

    #[test]
    fn what_is_hidden_folds_to_a_line_of_its_own() {
        let mut rows = board();
        rows[1] = at(2, Status::Hidden);
        let l = lines(&rows, &Layout::default(), "");
        assert_eq!(ids(&l), [1, 3]);
        assert!(l.contains(&Line::Fold(Status::Hidden)));
        let by_epic = Layout {
            by_epic: true,
            ..Default::default()
        };
        assert_eq!(ids(&lines(&rows, &by_epic, "")), [1, 3]);
        assert_eq!(ids(&lines(&rows, &by_epic, "status:hidden")), [2]);
    }

    #[test]
    fn a_search_opens_the_folds() {
        assert_eq!(ids(&lines(&board(), &Layout::default(), "pa-5")), [5]);
    }

    #[test]
    fn a_filter_stays_on_its_board() {
        let mut f = Filters::default();
        f.set("on-call", "pa-5".into());
        let shown = |slug| ids(&lines(&board(), &Layout::default(), f.of(slug)));
        assert_eq!(shown("on-call"), [5]);
        assert_eq!(shown("other"), [1, 2, 3]);
    }

    #[test]
    fn epics_gather_their_items() {
        let mut rows = board();
        let parent = |k: &str| {
            Some(Parent {
                key: k.into(),
                title: format!("{k} title"),
            })
        };
        Arc::make_mut(&mut rows[1]).parent = parent("PA-77");
        Arc::make_mut(&mut rows[2]).parent = parent("PA-4");
        Arc::make_mut(&mut rows[3]).kind = "epic".into();
        let by_epic = Layout {
            by_epic: true,
            ..Default::default()
        };
        let l = lines(&rows, &by_epic, "");
        let kid = |id| Line::Item {
            id,
            kid: true,
            last: true,
        };
        assert_eq!(
            l[..7],
            [
                Line::Epic {
                    key: "PA-77".into(),
                    title: "PA-77 title".into()
                },
                kid(2),
                Line::Rule(2),
                Line::item(4),
                kid(3),
                Line::Rule(5),
                Line::item(1),
            ]
        );
    }

    #[test]
    fn by_status_an_epic_is_only_found() {
        let mut rows = board();
        Arc::make_mut(&mut rows[1]).kind = "epic".into();
        let l = lines(&rows, &Layout::default(), "");
        assert_eq!(ids(&l), [1, 3]);
        assert!(l.contains(&Line::Head(Status::Progress, 1)));
        assert_eq!(ids(&lines(&rows, &Layout::default(), "is:epic")), [2]);
        let by_epic = Layout {
            by_epic: true,
            ..Default::default()
        };
        assert_eq!(ids(&lines(&rows, &by_epic, "")), [2, 1, 3]);
    }

    #[test]
    fn a_hidden_epic_is_a_plain_heading_until_unfolded() {
        let mut rows = vec![at(1, Status::Hidden), at(2, Status::Todo)];
        Arc::make_mut(&mut rows[0]).kind = "epic".into();
        Arc::make_mut(&mut rows[1]).parent = Some(Parent {
            key: "PA-1".into(),
            title: "t".into(),
        });
        let mut l = Layout {
            by_epic: true,
            ..Default::default()
        };
        assert_eq!(ids(&lines(&rows, &l, "")), [2]);
        l.open.insert(Status::Hidden);
        assert_eq!(ids(&lines(&rows, &l, "")), [1, 2]);
    }

    #[test]
    fn steps_and_jumps() {
        let l = lines(&board(), &Layout::default(), "");
        let item = |i| Some(Sel::Item(i));
        let fold = |s| Some(Sel::Fold(s));
        assert_eq!(step(&l, None, 1), item(1));
        assert_eq!(step(&l, item(1), -1), item(1));
        assert_eq!(step(&l, item(1), 1), item(2));
        assert_eq!(step(&l, item(2), 99), fold(Status::Closed));
        assert_eq!(jump(&l, item(1), true), item(2));
        assert_eq!(jump(&l, item(3), true), fold(Status::Idea));
        assert_eq!(jump(&l, fold(Status::Idea), true), fold(Status::Closed));
        assert_eq!(jump(&l, item(3), false), item(2));
        assert_eq!(jump(&l, item(2), false), item(1));
    }

    #[test]
    fn the_next_that_goes_round_and_never_stays() {
        let l = lines(&board(), &Layout::default(), "");
        let next = |at, of: &[i64]| next_that(&l, at, |id| of.contains(&id));
        let item = |i| Some(Sel::Item(i));
        assert_eq!(next(None, &[1, 3]), item(1));
        assert_eq!(next(item(1), &[1, 3]), item(3));
        assert_eq!(next(item(3), &[1, 3]), item(1));
        assert_eq!(next(Some(Sel::Fold(Status::Closed)), &[2]), item(2));
        assert_eq!(next(item(2), &[2]), None);
    }

    #[test]
    fn the_cursor_moves_on_from_what_left() {
        let old = lines(&board(), &Layout::default(), "");
        let mut left = board();
        left.remove(1);
        let new = lines(&left, &Layout::default(), "");
        assert_eq!(after(&old, &new, Sel::Item(2)), Some(Sel::Item(3)));
        assert_eq!(after(&old, &old, Sel::Item(3)), Some(Sel::Item(2)));
        assert_eq!(after(&[], &new, Sel::Item(8)), Some(Sel::Item(1)));
    }
}
