//! The list's lines: rows in turn order or under their epics, with the queue and what is closed
//! folded to a line each.

use std::collections::HashMap;
use std::sync::Arc;

use brd_model::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Section {
    You,
    Agents,
    Others,
    Queue,
    /// Closed, or set aside until something changes.
    Aside,
}

pub fn section(r: &Row) -> Section {
    if r.quiet {
        return Section::Aside;
    }
    match r.turn() {
        Turn::You => Section::You,
        Turn::Agents => Section::Agents,
        Turn::Others => Section::Others,
        Turn::Queue => Section::Queue,
        Turn::Closed => Section::Aside,
    }
}

/// What the cursor can be on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sel {
    Item(i64),
    Fold(Section),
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
    Fold(Section),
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
    pub queue: bool,
    pub aside: bool,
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
    let open = |s| match s {
        Section::Queue => searching || l.queue,
        Section::Aside => searching || l.aside,
        _ => true,
    };
    let mut rows: Vec<&Arc<Row>> = rows.iter().filter(|r| filter.matches(r)).collect();
    // What others wait on first, so that the solid yellow is one block above the housekeeping.
    rows.sort_by_key(|r| {
        let s = section(r);
        let verb = r.next.first().map(|n| n.verb);
        (s, s == Section::You && verb.is_some_and(Verb::housekeeping))
    });
    let mut out: Vec<Line> = vec![];
    let mut rules = 0;
    let mut rule = |out: &mut Vec<Line>| {
        if !out.is_empty() {
            rules += 1;
            out.push(Line::Rule(rules));
        }
    };
    let shown: Vec<&Arc<Row>> = rows.iter().copied().filter(|r| open(section(r))).collect();
    if l.by_epic {
        by_epic(&shown, &rows, &mut out, &mut rule);
        for s in [Section::Queue, Section::Aside] {
            if !searching && rows.iter().any(|r| section(r) == s) {
                rule(&mut out);
                out.push(Line::Fold(s));
            }
        }
        return out;
    }
    for s in [
        Section::You,
        Section::Agents,
        Section::Others,
        Section::Queue,
        Section::Aside,
    ] {
        if !rows.iter().any(|r| section(r) == s) {
            continue;
        }
        // An agent's work reads on from yours without a break: both are moving.
        rule(&mut out);
        if !searching && matches!(s, Section::Queue | Section::Aside) {
            out.push(Line::Fold(s));
        }
        out.extend(
            shown
                .iter()
                .filter(|r| section(r) == s)
                .map(|r| Line::item(r.id)),
        );
    }
    out
}

/// What is yours and belongs to no epic, epics in the order of their most pressing item, the rest.
fn by_epic(
    shown: &[&Arc<Row>],
    all: &[&Arc<Row>],
    out: &mut Vec<Line>,
    rule: &mut impl FnMut(&mut Vec<Line>),
) {
    let epics: HashMap<&str, &Arc<Row>> = (all.iter())
        .filter(|r| r.kind == "epic")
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
    let (yours, loose): (Vec<_>, Vec<_>) =
        (loose.into_iter()).partition(|r| section(r) == Section::You);
    out.extend(yours.iter().map(|r| Line::item(r.id)));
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
            Line::Rule(_) => fresh = true,
            l => {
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

/// Your next item: below where `at` was in `old`, else the first there is.
pub fn next_yours(
    old: &[Line],
    new: &[Line],
    at: Option<Sel>,
    yours: impl Fn(i64) -> bool,
) -> Option<Sel> {
    let is_yours = |s: &Sel| matches!(s, Sel::Item(id) if yours(*id)) && Some(*s) != at;
    let left: Vec<Sel> = (new.iter().filter_map(Line::sel))
        .filter(is_yours)
        .collect();
    let from = (old.iter()).position(|l| at.is_some() && l.sel() == at);
    let below =
        from.and_then(|i| (old[i + 1..].iter().filter_map(Line::sel)).find(|s| left.contains(s)));
    below.or_else(|| left.first().copied())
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
    use crate::moves::tests::{next, row};

    fn at(id: i64, turn: Turn, verb: Verb) -> Arc<Row> {
        let mut r = row(id);
        r.next = vec![next(turn, verb, "x")];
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
            at(1, Turn::You, Verb::Fold),
            at(2, Turn::You, Verb::Finish),
            at(3, Turn::Others, Verb::Review),
            at(4, Turn::Queue, Verb::Queued),
            at(5, Turn::Closed, Verb::Closed),
        ]
    }

    #[test]
    fn pressing_moves_come_before_housekeeping_and_the_rest_folds() {
        let l = lines(&board(), &Layout::default(), "");
        assert_eq!(ids(&l), [2, 1, 3]);
        assert_eq!(
            l[l.len() - 3..],
            [
                Line::Fold(Section::Queue),
                Line::Rule(3),
                Line::Fold(Section::Aside)
            ]
        );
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
        assert_eq!(shown("other"), [2, 1, 3]);
    }

    #[test]
    fn quiet_rows_are_set_aside() {
        let mut r = Arc::unwrap_or_clone(at(9, Turn::Others, Verb::Review));
        r.quiet = true;
        assert_eq!(
            lines(&[Arc::new(r)], &Layout::default(), ""),
            [Line::Fold(Section::Aside)]
        );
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
        Arc::make_mut(&mut rows[2]).parent = parent("PA-4");
        Arc::make_mut(&mut rows[1]).parent = parent("PA-77");
        Arc::make_mut(&mut rows[3]).kind = "epic".into();
        let l = lines(
            &rows,
            &Layout {
                by_epic: true,
                ..Default::default()
            },
            "",
        );
        // PA-1 is yours and has no epic.
        assert_eq!(l[..2], [Line::item(1), Line::Rule(1)]);
        assert_eq!(
            l[2..8],
            [
                Line::Epic {
                    key: "PA-77".into(),
                    title: "PA-77 title".into()
                },
                Line::Item {
                    id: 2,
                    kid: true,
                    last: true
                },
                Line::Rule(2),
                Line::item(4),
                Line::Item {
                    id: 3,
                    kid: true,
                    last: true
                },
                Line::Rule(3),
            ]
        );
        assert_eq!(ids(&l), [1, 2, 4, 3]);
    }

    #[test]
    fn steps_and_jumps() {
        let l = lines(&board(), &Layout::default(), "");
        let item = |i| Some(Sel::Item(i));
        assert_eq!(step(&l, None, 1), item(2));
        assert_eq!(step(&l, item(2), -1), item(2));
        assert_eq!(step(&l, item(1), 1), item(3));
        assert_eq!(step(&l, item(2), 99), Some(Sel::Fold(Section::Aside)));
        assert_eq!(jump(&l, item(2), true), item(3));
        assert_eq!(jump(&l, item(3), true), Some(Sel::Fold(Section::Queue)));
        assert_eq!(jump(&l, item(1), false), item(2));
        assert_eq!(jump(&l, item(3), false), item(2));
    }

    #[test]
    fn after_a_move_the_cursor_goes_on_down_your_items() {
        let you = |ids: &[i64]| -> Vec<Arc<Row>> {
            let mut rows: Vec<_> = (1..=4).map(|i| at(i, Turn::Others, Verb::Review)).collect();
            for i in ids {
                rows[*i as usize - 1] = at(*i, Turn::You, Verb::Merge);
            }
            rows
        };
        let go = |from: i64, before: &[i64], left: &[i64]| {
            let l = |ids| lines(&you(ids), &Layout::default(), "");
            let to = next_yours(&l(before), &l(left), Some(Sel::Item(from)), |id| {
                left.contains(&id)
            });
            to.map(|s| match s {
                Sel::Item(id) => id,
                Sel::Fold(_) => panic!("a fold line"),
            })
        };
        assert_eq!(go(2, &[1, 2, 3], &[1, 3]), Some(3));
        // From the last one back to the first, past what is someone else's.
        assert_eq!(go(3, &[1, 2, 3], &[1, 2]), Some(1));
        // The one below isn't yours any more either.
        assert_eq!(go(1, &[1, 2, 3], &[3]), Some(3));
        assert_eq!(go(1, &[1], &[]), None);
    }

    #[test]
    fn your_next_item_from_a_fold_or_from_nowhere_is_the_first() {
        let l = lines(&board(), &Layout::default(), "");
        let yours = |id| id <= 2;
        let next = |at| next_yours(&l, &l, at, yours);
        assert_eq!(next(None), Some(Sel::Item(2)));
        assert_eq!(next(Some(Sel::Item(2))), Some(Sel::Item(1)));
        assert_eq!(next(Some(Sel::Fold(Section::Queue))), Some(Sel::Item(2)));
    }

    #[test]
    fn the_cursor_moves_on_from_what_left() {
        let old = lines(&board(), &Layout::default(), "");
        let new = lines(&board()[..3], &Layout::default(), "");
        assert_eq!(after(&old, &new, Sel::Item(1)), Some(Sel::Item(3)));
        assert_eq!(after(&old, &new, Sel::Item(3)), Some(Sel::Item(1)));
        assert_eq!(after(&[], &new, Sel::Item(8)), Some(Sel::Item(2)));
    }
}
