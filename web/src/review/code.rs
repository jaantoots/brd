//! What of a diff is on screen, and its lines drawn. Pure: text in, HTML out, as a big file has
//! too many lines to make each a node of the framework's.

use std::collections::HashSet;
use std::fmt::Write as _;

use brd_model::review::*;

use crate::marks::esc;

/// Lines you chose, by their numbers on one side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chosen {
    pub path: String,
    pub side: Side,
    pub from: u32,
    pub to: u32,
    /// The one clicked first; a second click with shift goes from here.
    pub anchor: u32,
}

impl Chosen {
    pub fn one(path: String, side: Side, line: u32) -> Self {
        Self {
            path,
            side,
            from: line,
            to: line,
            anchor: line,
        }
    }

    pub fn stretch(&self, line: u32) -> Self {
        Self {
            from: self.anchor.min(line),
            to: self.anchor.max(line),
            ..self.clone()
        }
    }

    fn has(&self, n: Option<u32>) -> bool {
        n.is_some_and(|n| (self.from..=self.to).contains(&n))
    }

    /// Which lines of a hunk it covers: those numbered on its side, and what the other side has
    /// between two of them.
    pub fn covers(&self, h: &Hunk) -> Vec<bool> {
        let mut last = None;
        (h.lines.iter())
            .map(|l| {
                let n = match self.side {
                    Side::Old => l.old,
                    Side::New => l.new,
                };
                match n {
                    Some(n) => {
                        last = Some(n);
                        self.has(Some(n))
                    }
                    None => last.is_some_and(|n| n >= self.from && n < self.to),
                }
            })
            .collect()
    }
}

/// Whether a line has this number on that side.
pub fn is_at(l: &DiffLine, side: Side, n: u32) -> bool {
    match side {
        Side::Old => l.old == Some(n),
        Side::New => l.new == Some(n),
    }
}

// ---- between the hunks ----

/// Lines between two hunks, by their numbers on the new side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gap {
    pub from: u32,
    pub to: u32,
    /// What to add for the number on the old side.
    pub shift: i64,
}

impl Gap {
    pub fn len(&self) -> u32 {
        self.to + 1 - self.from
    }
}

/// The gap above hunk `i`, or below the last one when `i` is their number. `total` is how many
/// lines the new side has, once its text is here.
pub fn gap(hunks: &[Hunk], i: usize, total: Option<u32>) -> Option<Gap> {
    // The new side's next number after a hunk; one that only removes stands after `new_start`.
    let end = |h: &Hunk| h.new_start + h.new_lines + u32::from(h.new_lines == 0);
    let old_end = |h: &Hunk| h.old_start + h.old_lines + u32::from(h.old_lines == 0);
    let above = i.checked_sub(1).and_then(|i| hunks.get(i));
    let from = above.map_or(1, end);
    let to = match hunks.get(i) {
        Some(h) => (h.new_start + u32::from(h.new_lines == 0)).checked_sub(1)?,
        None => total?,
    };
    let shift = above.map_or(0, |h| i64::from(old_end(h)) - i64::from(end(h)));
    (from <= to && !hunks.is_empty()).then_some(Gap { from, to, shift })
}

// ---- what is left to look at ----

const AROUND: usize = 3;

/// Which lines of a hunk to show when what is reviewed is out of the way: what is left, with a
/// few lines around it. None: nothing is left.
pub fn left(h: &Hunk, marked: &[bool], pinned: &[bool]) -> Option<Vec<bool>> {
    let hot: Vec<usize> = (h.lines.iter().enumerate())
        .filter(|(i, l)| (l.kind != Kind::Context && !marked[*i]) || pinned.get(*i) == Some(&true))
        .map(|(i, _)| i)
        .collect();
    if hot.is_empty() {
        return None;
    }
    let mut show = vec![false; h.lines.len()];
    for i in hot {
        let to = (i + AROUND + 1).min(show.len());
        show[i.saturating_sub(AROUND)..to].fill(true);
    }
    // A fold takes a line too, so one of a few lines saves nothing.
    let mut i = 0;
    while i < show.len() {
        let end = (i..show.len()).find(|j| show[*j]).unwrap_or(show.len());
        if end - i <= AROUND {
            show[i..end].fill(true);
        }
        i = end + 1;
    }
    Some(show)
}

/// The run of changed lines around one.
pub fn run(h: &Hunk, i: usize) -> std::ops::Range<usize> {
    let changed = |i: &usize| h.lines[*i].kind != Kind::Context;
    let from = (0..=i).rev().take_while(changed).last().unwrap_or(i);
    let to = (i..h.lines.len()).take_while(changed).last().unwrap_or(i);
    from..to + 1
}

// ---- words that changed ----

type Ranges = Vec<(usize, usize)>;

fn words(s: &str) -> Vec<&str> {
    let class = |c: char| match c {
        c if c.is_alphanumeric() || c == '_' => 0,
        c if c.is_whitespace() => 1,
        _ => 2,
    };
    let mut out = vec![];
    let mut from = 0;
    let mut last = None;
    for (i, c) in s.char_indices() {
        let k = class(c);
        if last.is_some_and(|l| l != k || k == 2) {
            out.push(&s[from..i]);
            from = i;
        }
        last = Some(k);
    }
    if from < s.len() {
        out.push(&s[from..]);
    }
    out
}

/// What differs between two lines, in bytes; nothing when they have too little in common.
pub fn differ(a: &str, b: &str) -> Option<(Ranges, Ranges)> {
    let (wa, wb) = (words(a), words(b));
    let (n, m) = (wa.len(), wb.len());
    if n * m > 60_000 {
        return None;
    }
    // The longest run of words in both.
    let mut len = vec![0u16; (n + 1) * (m + 1)];
    let at = |i: usize, j: usize| i * (m + 1) + j;
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            len[at(i, j)] = if wa[i] == wb[j] {
                len[at(i + 1, j + 1)] + 1
            } else {
                len[at(i + 1, j)].max(len[at(i, j + 1)])
            };
        }
    }
    let (mut ka, mut kb) = (vec![false; n], vec![false; m]);
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if wa[i] == wb[j] {
            (ka[i], kb[j]) = (true, true);
            (i, j) = (i + 1, j + 1);
        } else if len[at(i + 1, j)] >= len[at(i, j + 1)] {
            i += 1;
        } else {
            j += 1;
        }
    }
    let ink = |s: &str| s.chars().filter(|c| !c.is_whitespace()).count();
    let same: usize = (wa.iter().zip(&ka))
        .filter(|(_, k)| **k)
        .map(|(w, _)| ink(w))
        .sum();
    if same * 5 < ink(a) + ink(b) {
        return None;
    }
    let ranges = |words: &[&str], kept: &[bool]| {
        let mut out: Ranges = vec![];
        let mut pos = 0;
        for (w, k) in words.iter().zip(kept) {
            let end = pos + w.len();
            match out.last_mut() {
                _ if *k => {}
                Some(l) if l.1 == pos => l.1 = end,
                _ => out.push((pos, end)),
            }
            pos = end;
        }
        out
    };
    Some((ranges(&wa, &ka), ranges(&wb, &kb)))
}

/// By line of the hunk: the nth line removed beside the nth added in each run.
pub fn changed_words(h: &Hunk) -> Vec<Ranges> {
    let mut out = vec![vec![]; h.lines.len()];
    let mut i = 0;
    while i < h.lines.len() {
        if h.lines[i].kind == Kind::Context {
            i += 1;
            continue;
        }
        let run = run(h, i);
        let of = |k: Kind| run.clone().filter(move |i| h.lines[*i].kind == k);
        for (a, b) in of(Kind::Old).zip(of(Kind::New)) {
            if let Some((x, y)) = differ(&h.lines[a].text, &h.lines[b].text) {
                (out[a], out[b]) = (x, y);
            }
        }
        i = run.end;
    }
    out
}

// ---- drawing ----

/// A line's text with its colours, and `words` within it set off.
fn paint(out: &mut String, text: &str, colours: Option<&Vec<(u8, String)>>, words: &Ranges) {
    // What cannot be read as UTF-8 may be cut differently there.
    let fits = |c: &&Vec<(u8, String)>| {
        let mut rest = text;
        c.iter()
            .all(|(_, s)| (rest.strip_prefix(s.as_str())).map(|r| rest = r).is_some())
            && rest.is_empty()
    };
    let plain = vec![(0, text.to_string())];
    let mut pos = 0;
    for (token, s) in colours.filter(fits).unwrap_or(&plain) {
        let end = pos + s.len();
        let mut cuts = vec![pos];
        for (a, b) in words {
            cuts.extend([*a, *b].into_iter().filter(|c| (pos + 1..end).contains(c)));
        }
        cuts.push(end);
        for c in cuts.windows(2) {
            let piece = esc(&text[c[0]..c[1]]);
            let word = words.iter().any(|(a, b)| (*a..*b).contains(&c[0]));
            match (Token::of(*token).class(), word) {
                ("", false) => out.push_str(&piece),
                (t, w) => {
                    let w = if w { " w" } else { "" };
                    let _ = write!(out, r#"<span class="{t}{w}">{piece}</span>"#);
                }
            }
        }
        pos = end;
    }
}

/// The full text of both sides, once it is here.
#[derive(Clone, Copy, Default)]
pub struct Texts<'a> {
    pub old: Option<&'a Text>,
    pub new: Option<&'a Text>,
}

fn number(out: &mut String, side: &str, n: Option<u32>) {
    let _ = match n {
        Some(n) => write!(out, r#"<b data-{side}="{n}">{n}</b>"#),
        None => write!(out, "<b></b>"),
    };
}

pub struct Drawing<'a> {
    pub hunk: &'a Hunk,
    pub texts: Texts<'a>,
    pub marked: &'a [bool],
    /// Which lines to show; all when none.
    pub show: Option<&'a [bool]>,
    pub chosen: &'a [bool],
}

/// The lines `range` of a hunk. `data-l` is a line's place in it.
pub fn draw(d: &Drawing, words: &[Ranges], range: std::ops::Range<usize>) -> String {
    let mut out = String::with_capacity(range.len() * 160);
    let mut folded = 0;
    let fold = |out: &mut String, n: &mut usize| {
        if *n > 0 {
            let _ = write!(
                out,
                r#"<div class="l cut" data-unfold title="lines reviewed; show them"><code>✓ {n}</code></div>"#
            );
            *n = 0;
        }
    };
    for i in range {
        if d.show.is_some_and(|s| !s[i]) {
            folded += 1;
            continue;
        }
        fold(&mut out, &mut folded);
        let l = &d.hunk.lines[i];
        let (class, text, n) = match l.kind {
            Kind::Old => ("l del", d.texts.old, l.old),
            Kind::New => ("l add", d.texts.new, l.new),
            Kind::Context => ("l", d.texts.new, l.new),
        };
        let on = |yes: bool, c: &'static str| if yes { c } else { "" };
        let _ = write!(
            out,
            r#"<div class="{class}{}{}" data-l="{i}"><i></i>"#,
            on(d.marked[i], " seen"),
            on(d.chosen.get(i) == Some(&true), " chosen"),
        );
        number(&mut out, "old", l.old);
        number(&mut out, "new", l.new);
        out.push_str("<code>");
        let colours = text.zip(n).and_then(|(t, n)| t.get(n as usize - 1));
        paint(&mut out, &l.text, colours, &words[i]);
        if l.noeol {
            out.push_str(r#"<span class="noeol" title="no newline at the end">⏎</span>"#);
        }
        out.push_str("</code></div>");
    }
    fold(&mut out, &mut folded);
    out
}

/// Lines from a gap, `from` to `to` on the new side.
pub fn draw_gap(gap: &Gap, from: u32, to: u32, text: &Text, chosen: Option<&Chosen>) -> String {
    let mut out = String::new();
    for n in from..=to {
        let old = u32::try_from(i64::from(n) + gap.shift).ok();
        let on = chosen.is_some_and(|c| c.has(if c.side == Side::New { Some(n) } else { old }));
        let _ = write!(
            out,
            r#"<div class="l far{}"><i></i>"#,
            if on { " chosen" } else { "" }
        );
        number(&mut out, "old", old);
        number(&mut out, "new", Some(n));
        out.push_str("<code>");
        if let Some(line) = text.get(n as usize - 1) {
            let plain: String = line.iter().map(|(_, s)| s.as_str()).collect();
            paint(&mut out, &plain, Some(line), &vec![]);
        }
        out.push_str("</code></div>");
    }
    out
}

// ---- which files ----

/// `*` stays within a directory, `**` doesn't.
fn glob(g: &[u8], s: &[u8]) -> bool {
    match g {
        [] => s.is_empty(),
        [b'*', b'*', b'/', rest @ ..] => {
            glob(rest, s) || (0..s.len()).any(|i| s[i] == b'/' && glob(rest, &s[i + 1..]))
        }
        [b'*', b'*', rest @ ..] => (0..=s.len()).any(|i| glob(rest, &s[i..])),
        [b'*', rest @ ..] => {
            let end = s.iter().position(|c| *c == b'/').unwrap_or(s.len());
            (0..=end).any(|i| glob(rest, &s[i..]))
        }
        [b'?', rest @ ..] => s.first().is_some_and(|c| *c != b'/') && glob(rest, &s[1..]),
        [c, rest @ ..] => s.first() == Some(c) && glob(rest, &s[1..]),
    }
}

/// Words that a file's path has, globs, `is:todo` and the like; `a|b` is either and `!a` not.
pub fn matches(filter: &str, f: &FileDiff, left: usize) -> bool {
    let path = f.path.to_lowercase();
    let old = f.old_path.as_deref().unwrap_or_default().to_lowercase();
    let one = |t: &str| {
        if let Some(is) = t.strip_prefix("is:") {
            let total = f.ids().count();
            return match is {
                "reviewed" | "done" => left == 0,
                "todo" | "left" => left > 0,
                "partly" => left > 0 && left < total,
                "generated" => f.generated,
                "binary" => f.binary,
                s => f.status.name() == s,
            };
        }
        if !t.contains(['*', '?']) {
            return path.contains(t) || old.contains(t);
        }
        let name = path.rsplit('/').next().unwrap_or(&path);
        // From any directory on.
        let anywhere = format!("**/{t}");
        [path.as_str(), name, &old]
            .iter()
            .any(|p| glob(anywhere.as_bytes(), p.as_bytes()))
    };
    filter.to_lowercase().split_whitespace().all(|t| {
        let (not, t) = match t.strip_prefix('!') {
            Some(t) => (true, t),
            None => (false, t),
        };
        t.is_empty() || t.split('|').filter(|t| !t.is_empty()).any(one) != not
    })
}

/// Which of a file's lines are marked, hunk by hunk.
pub fn marked(h: &Hunk, marks: &HashSet<String>) -> Vec<bool> {
    (h.lines.iter())
        .map(|l| !l.id.is_empty() && marks.contains(&l.id))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(kind: Kind, old: Option<u32>, new: Option<u32>, text: &str) -> DiffLine {
        DiffLine {
            kind,
            old,
            new,
            text: text.into(),
            noeol: false,
            id: match kind {
                Kind::Context => String::new(),
                _ => format!("{old:?}{new:?}"),
            },
        }
    }

    /// Ten lines, the 5th replaced by two.
    fn hunk() -> Hunk {
        let mut lines: Vec<_> = (1..5)
            .map(|n| line(Kind::Context, Some(n), Some(n), "x"))
            .collect();
        lines.push(line(Kind::Old, Some(5), None, "let a = 1;"));
        lines.push(line(Kind::New, None, Some(5), "let a = 2;"));
        lines.push(line(Kind::New, None, Some(6), "<b>"));
        lines.extend((6..11).map(|n| line(Kind::Context, Some(n), Some(n + 1), "x")));
        Hunk {
            old_start: 1,
            old_lines: 10,
            new_start: 1,
            new_lines: 11,
            section: String::new(),
            lines,
        }
    }

    #[test]
    fn gaps_lie_between_hunks() {
        let h = |old_start, old_lines, new_start, new_lines| Hunk {
            old_start,
            old_lines,
            new_start,
            new_lines,
            ..Default::default()
        };
        let all = [h(10, 3, 10, 5), h(30, 2, 31, 0)];
        let is = |i, total| gap(&all, i, total).map(|g| (g.from, g.to, g.shift));
        assert_eq!(is(0, None), Some((1, 9, 0)));
        assert_eq!(is(1, None), Some((15, 31, -2)));
        assert_eq!(is(2, None), None);
        assert_eq!(is(2, Some(40)), Some((32, 40, 0)));
        assert_eq!(gap(&[h(1, 3, 1, 3)], 0, None), None);
        assert_eq!(gap(&[], 0, Some(9)), None);
    }

    #[test]
    fn what_is_reviewed_folds_around_what_is_left() {
        let h = hunk();
        let mut marks = vec![false; h.lines.len()];
        let show = left(&h, &marks, &[]).unwrap();
        let shown: Vec<usize> = (0..show.len()).filter(|i| show[*i]).collect();
        // Both ends are too short to fold.
        assert_eq!(shown, (0..12).collect::<Vec<_>>());
        marks[4..7].fill(true);
        assert_eq!(left(&h, &marks, &[]), None);
        // A thread keeps its line in sight.
        let mut pinned = vec![false; h.lines.len()];
        pinned[0] = true;
        // Its own and three after it; the eight below fold.
        assert_eq!(
            left(&h, &marks, &pinned)
                .unwrap()
                .iter()
                .filter(|s| **s)
                .count(),
            4
        );
    }

    #[test]
    fn a_choice_takes_what_was_removed_inside_it() {
        let h = hunk();
        let c = Chosen::one("f".into(), Side::New, 5).stretch(4);
        let covers = c.covers(&h);
        let which: Vec<usize> = (0..covers.len()).filter(|i| covers[*i]).collect();
        assert_eq!(which, [3, 4, 5]);
        assert_eq!(run(&h, 5), 4..7);
    }

    #[test]
    fn only_the_words_that_changed_are_set_off() {
        assert_eq!(
            differ("let a = 1;", "let a = 22;"),
            Some((vec![(8, 9)], vec![(8, 10)]))
        );
        assert_eq!(differ("let a = 1;", "return foo(bar)"), None);
    }

    #[test]
    fn text_is_escaped_and_coloured() {
        let h = hunk();
        let mut text: Text = vec![vec![(0, "x".into())]; 11];
        text[4] = vec![
            (4, "let".into()),
            (0, " a = ".into()),
            (3, "2".into()),
            (0, ";".into()),
        ];
        let no = vec![false; h.lines.len()];
        let d = Drawing {
            hunk: &h,
            texts: Texts {
                old: None,
                new: Some(&text),
            },
            marked: &no,
            show: None,
            chosen: &no,
        };
        let html = draw(&d, &changed_words(&h), 0..h.lines.len());
        assert!(
            html.contains("&lt;b&gt;") && !html.contains("<b>&lt;"),
            "{html}"
        );
        assert!(html.contains(r#"<span class="t-key">let</span>"#), "{html}");
        assert!(html.contains(r#"<span class="t-num w">2</span>"#), "{html}");
        assert_eq!(html.matches("data-l=").count(), h.lines.len());
    }

    #[test]
    fn files_are_found_by_words_globs_and_state() {
        let f = FileDiff {
            path: "src/web/App.test.tsx".into(),
            ..Default::default()
        };
        let is = |q| matches(q, &f, 2);
        assert!(is("") && is("app web") && is("*.tsx") && is("web/*.tsx") && is("src/**/*.tsx"));
        assert!(is("is:todo") && is("!*.lock") && is("nope|test") && is("is:modified"));
        assert!(!is("!test") && !is("src/*.tsx") && !is("is:done") && !is("*.ts"));
    }
}
