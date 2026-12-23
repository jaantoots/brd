//! The row's drawings. A PR is a bar standing on its base branch: as tall as its review has got,
//! broken when CI fails, leaning when it conflicts, with a dot above it for open threads. Bars on
//! shared ground are one stack, landed ones lie below it. Hue says whose turn, and nothing else.

use std::fmt::Write as _;

use brd_model::*;

use crate::time;

/// Attribute- and text-safe.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tone {
    You,
    Agents,
    Review,
    Stacked,
    Past,
}

impl Tone {
    pub fn class(self) -> &'static str {
        match self {
            Self::You => "you",
            Self::Agents => "agents",
            Self::Review => "review",
            Self::Stacked => "stacked",
            Self::Past => "past",
        }
    }
}

pub fn tone(p: &RowPr, r: &Row) -> Tone {
    let Some(verb) = p.next else {
        return Tone::Past;
    };
    match (r.next.iter().find(|n| n.verb == verb)).map(|n| n.turn) {
        // A row set aside asks for nothing.
        Some(Turn::You) if !r.quiet => Tone::You,
        Some(Turn::Agents) => Tone::Agents,
        _ if verb == Verb::Stacked => Tone::Stacked,
        _ => Tone::Review,
    }
}

/// How far review has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    Draft,
    Review,
    Approved,
}

pub fn reach(p: &RowPr) -> Reach {
    if p.pr.state == PrState::Draft {
        Reach::Draft
    } else if p.pr.review == Review::Approved || p.next == Some(Verb::Merge) {
        Reach::Approved
    } else {
        Reach::Review
    }
}

/// Repos, then stacks from the bottom up, the ones with your move first.
pub fn stacks(r: &Row) -> Vec<Vec<Vec<&RowPr>>> {
    fn walk<'a>(p: &'a RowPr, live: &[&'a RowPr], out: &mut Vec<&'a RowPr>) {
        if out.iter().any(|q| q.pr.id() == p.pr.id()) {
            return;
        }
        out.push(p);
        for q in live {
            if q.pr.repo == p.pr.repo && q.stacked_on == Some(p.pr.number) {
                walk(q, live, out);
            }
        }
    }
    let live: Vec<&RowPr> = r.prs.iter().filter(|p| p.pr.state.live()).collect();
    let mut repos: Vec<Vec<Vec<&RowPr>>> = vec![];
    for p in &live {
        let below = |n| (live.iter()).any(|q| q.pr.repo == p.pr.repo && q.pr.number == n);
        if p.stacked_on.is_some_and(below) {
            continue;
        }
        let mut stack = vec![];
        walk(p, &live, &mut stack);
        match repos.iter_mut().find(|s| s[0][0].pr.repo == p.pr.repo) {
            Some(s) => s.push(stack),
            None => repos.push(vec![stack]),
        }
    }
    let rank = |s: &Vec<&RowPr>| s.iter().map(|p| tone(p, r)).min();
    for repo in &mut repos {
        repo.sort_by_key(|s| (rank(s), usize::MAX - s.len()));
    }
    repos.sort_by_key(|s| {
        let n: usize = s.iter().map(Vec::len).sum();
        (rank(&s[0]), usize::MAX - n)
    });
    repos
}

pub fn past(r: &Row) -> Vec<&RowPr> {
    let mut out: Vec<&RowPr> = r.prs.iter().filter(|p| !p.pr.state.live()).collect();
    out.sort_by_key(|p| (p.pr.state, p.pr.number));
    out
}

/// Stands on a branch that is neither the default nor another PR of the item.
fn foreign(stack: &[&RowPr]) -> bool {
    stack[0].stacked_on.is_none() && !stack[0].pr.on_default
}

/// The PR's state in words, for its title.
pub fn say(p: &RowPr) -> String {
    let pr = &p.pr;
    if !pr.state.live() {
        return if pr.state == PrState::Merged {
            "landed".into()
        } else {
            "closed unmerged".into()
        };
    }
    let mut out = vec![
        match reach(p) {
            Reach::Draft => "draft",
            Reach::Approved if pr.review == Review::Approved => "approved",
            Reach::Approved => "needs no review",
            Reach::Review if pr.review == Review::Changes => "changes requested",
            Reach::Review => "in review",
        }
        .to_string(),
        match pr.ci {
            Ci::None => "no CI",
            Ci::Pending => "CI running",
            Ci::Pass => "CI green",
            Ci::Fail => "CI failing",
        }
        .into(),
    ];
    if pr.conflict {
        out.push("conflicts".into());
    }
    match pr.threads {
        0 => {}
        1 => out.push("1 open thread".into()),
        n => out.push(format!("{n} open threads")),
    }
    if let Some(n) = p.stacked_on {
        out.push(format!("on #{n}"));
    } else if !pr.on_default {
        out.push(format!("on {}", pr.base));
    }
    out.join(", ")
}

/// Sizes of a bar.
pub struct Dims {
    pub w: f64,
    pub draft: f64,
    pub review: f64,
    pub approved: f64,
    /// The break in a failing one.
    gap: f64,
    dot: f64,
    lean: f64,
}

pub const SMALL: Dims = Dims {
    w: 6.0,
    draft: 5.0,
    review: 10.5,
    approved: 16.0,
    gap: 2.0,
    dot: 1.8,
    lean: 0.38,
};

impl Dims {
    fn height(&self, r: Reach) -> f64 {
        match r {
            Reach::Draft => self.draft,
            Reach::Review => self.review,
            Reach::Approved => self.approved,
        }
    }
}

/// One bar with its foot at `(x, ground)`.
pub fn bar(p: &RowPr, x: f64, ground: f64, d: &Dims, tone: Tone) -> String {
    let h = d.height(reach(p));
    let lean = if p.pr.conflict { d.lean } else { 0.0 };
    let mut s = String::new();
    let mut quad = |y0: f64, y1: f64, dx: f64| {
        let (a, b) = (x + dx + lean * y0, x + dx + lean * y1);
        let _ = write!(
            s,
            r#"<path d="M{:.1} {:.1}L{:.1} {:.1}h{}L{:.1} {:.1}Z"/>"#,
            a,
            ground - y0,
            b,
            ground - y1,
            d.w,
            a + d.w,
            ground - y0
        );
    };
    let failing = p.pr.ci == Ci::Fail;
    if failing {
        let half = ((h - d.gap) / 2.0).max(1.5);
        quad(0.0, half, 0.0);
        quad(half + d.gap, half * 2.0 + d.gap, d.w * 0.4);
    } else {
        quad(0.0, h, 0.0);
    }
    if p.pr.threads > 0 || p.pr.review == Review::Changes {
        let _ = write!(
            s,
            r#"<circle cx="{:.1}" cy="{:.1}" r="{}"/>"#,
            x + d.w / 2.0 + lean * h,
            ground - h - d.dot * 1.7,
            d.dot
        );
    }
    let class = if failing { "fail" } else { tone.class() };
    format!(r#"<g class="m {class}">{s}</g>"#)
}

fn title(p: &RowPr) -> String {
    format!(
        "<title>{} {} ({})</title>",
        p.pr.id().short(),
        esc(p.pr.bare_title()),
        say(p)
    )
}

fn pip(p: &RowPr, x: f64, y: f64, z: f64) -> String {
    let shape = if p.pr.state == PrState::Merged {
        format!(r#"<rect x="{x}" y="{y}" width="{z}" height="{z}"/>"#)
    } else {
        format!(r#"<path class="struck" d="M{x} {}L{} {y}"/>"#, y + z, x + z)
    };
    format!(r#"<g class="m past">{}{shape}</g>"#, title(p))
}

const STRIP_W: f64 = 126.0;

/// The PRs of a row, 26 high. Returns the drawing, or nothing when there are none.
pub fn strip(r: &Row) -> Option<String> {
    if r.prs.is_empty() {
        return None;
    }
    let (ground, groups) = (20.0, stacks(r));
    let n: usize = groups.iter().flatten().map(Vec::len).sum();
    let gaps = groups.iter().map(|g| g.len() * 4 + 5).sum::<usize>() as f64;
    // Many PRs close ranks rather than run into the next column.
    let pitch = f64::min(8.0, (STRIP_W - gaps) / n.max(1) as f64);
    let (mut s, mut x) = (String::new(), 1.0);
    for (i, repo) in groups.iter().enumerate() {
        x += if i > 0 { 5.0 } else { 0.0 };
        for (j, stack) in repo.iter().enumerate() {
            x += if j > 0 { 4.0 } else { 0.0 };
            let from = x;
            for p in stack {
                let b = bar(p, x, ground, &SMALL, tone(p, r));
                s.push_str(&b.replacen('>', &format!(">{}", title(p)), 1));
                x += pitch + if p.pr.conflict { 4.0 } else { 0.0 };
            }
            let _ = write!(
                s,
                r#"<path class="ground{}" d="M{} {}H{:.1}"/>"#,
                if foreign(stack) { " foreign" } else { "" },
                from - 1.0,
                ground + 0.5,
                x - pitch + SMALL.w + 1.0
            );
        }
    }
    let past = past(r);
    if n == 0 {
        let to = past.len() as f64 * 5.0;
        let _ = write!(s, r#"<path class="ground" d="M0 {}H{to}"/>"#, ground + 0.5);
    }
    let mut x = 1.0;
    for p in past {
        s.push_str(&pip(p, x, ground + 2.0, 3.0));
        x += 5.0;
        if x > STRIP_W {
            break;
        }
    }
    Some(s)
}

/// Every mark once, with what it says: `(drawing, words)`, 20 wide and 26 high.
pub fn legend() -> Vec<(String, &'static str)> {
    let plain = |number| RowPr {
        pr: Pr {
            owner: String::new(),
            repo: String::new(),
            number,
            url: String::new(),
            title: String::new(),
            author: String::new(),
            state: PrState::Open,
            ci: Ci::Pass,
            review: Review::Required,
            threads: 0,
            conflict: false,
            base: String::new(),
            head: String::new(),
            on_default: true,
            reviewers: vec![],
            requested: vec![],
            additions: 0,
            deletions: 0,
            updated_at: String::new(),
        },
        stacked_on: None,
        next: Some(Verb::Review),
    };
    let with = |change: &dyn Fn(&mut RowPr)| {
        let mut p = plain(1);
        change(&mut p);
        vec![p]
    };
    let on_top = RowPr {
        stacked_on: Some(1),
        next: Some(Verb::Stacked),
        ..plain(2)
    };
    let all = [
        ("in review", with(&|_| ())),
        ("approved", with(&|p| p.pr.review = Review::Approved)),
        ("draft", with(&|p| p.pr.state = PrState::Draft)),
        ("CI failing", with(&|p| p.pr.ci = Ci::Fail)),
        ("conflict", with(&|p| p.pr.conflict = true)),
        ("open threads", with(&|p| p.pr.threads = 1)),
        ("stacked", vec![plain(1), on_top]),
        ("merged", with(&|p| p.pr.state = PrState::Merged)),
    ];
    let ground = 20.0;
    (all.into_iter())
        .map(|(words, prs)| {
            let mut s = String::new();
            for (i, p) in prs.iter().enumerate() {
                let x = 2.0 + 8.0 * i as f64;
                let tone = match p.next {
                    Some(Verb::Stacked) => Tone::Stacked,
                    _ => Tone::Review,
                };
                s.push_str(&if p.pr.state.live() {
                    bar(p, x, ground, &SMALL, tone)
                } else {
                    pip(p, x, ground + 2.0, 3.0)
                });
            }
            let to = prs.len() as f64 * 8.0 + 1.0;
            let _ = write!(s, r#"<path class="ground" d="M1 {}H{to}"/>"#, ground + 0.5);
            (s, words)
        })
        .collect()
}

// ---- on call: the same slot is time, now at the right ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Fired,
    /// After it was closed.
    Again,
    Talk,
}

/// When it happened and when it was talked about, oldest first.
pub fn events(r: &Row) -> Vec<(f64, Event, String)> {
    let mut out = vec![];
    let closed = r
        .closed
        .as_ref()
        .and_then(|c| time::parse(c.at.as_deref()?));
    let mut fired = |t: f64, what: String| {
        let kind = if closed.is_some_and(|c| t > c) {
            Event::Again
        } else {
            Event::Fired
        };
        out.push((t, kind, what));
    };
    for o in &r.seen {
        if let Some(t) = o.at.as_deref().and_then(time::parse) {
            let place = o.place.as_deref().unwrap_or_default();
            fired(t, format!("{place} {}", o.text).trim().to_string());
        }
    }
    for s in &r.sentry {
        if let Some(t) = time::parse(&s.first_seen) {
            fired(t, format!("{} first seen", s.id));
        }
        if let Some(t) = time::parse(&s.last_seen) {
            fired(t, format!("{} last seen, {} in all", s.id, s.count));
        }
    }
    for l in r.links.iter().filter(|l| l.kind == "slack") {
        let ts = l
            .reference
            .get("ts")
            .and_then(|t| t.as_str()?.parse::<f64>().ok());
        if let Some(t) = ts {
            out.push((t * 1000.0, Event::Talk, l.text()));
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

/// How far left of now, from 0 to 1. Logarithmic, so an hour ago and last month both show.
pub fn back(now: f64, t: f64) -> f64 {
    const YEAR: f64 = 24.0 * 365.0;
    let hours = ((now - t) / 3_600_000.0).max(0.0);
    ((1.0 + hours).ln() / (1.0 + YEAR).ln()).min(1.0)
}

pub fn timeline(r: &Row, now: f64) -> Option<String> {
    let events = events(r);
    let first = events.first()?.0;
    let (w, ground) = (STRIP_W - 4.0, 20.0);
    let x = |t: f64| w * (1.0 - back(now, t));
    Some(draw_time(
        r,
        &events,
        &x,
        ground,
        x(first),
        w,
        (13.0, 3.0, 3.0),
    ))
}

fn draw_time(
    r: &Row,
    events: &[(f64, Event, String)],
    x: &impl Fn(f64) -> f64,
    ground: f64,
    from: f64,
    to: f64,
    (tall, low, w): (f64, f64, f64),
) -> String {
    let closed = r
        .closed
        .as_ref()
        .and_then(|c| time::parse(c.at.as_deref()?));
    let end = closed.map_or(to, x);
    let mut s = format!(
        r#"<path class="ground" d="M{from:.1} {}H{end:.1}"/>"#,
        ground + 0.5
    );
    if let Some(t) = closed {
        let _ = write!(
            s,
            r#"<g><title>{} closed</title><path class="ground" d="M{end:.1} {}V{}"/></g>"#,
            time::stamp(t),
            ground - tall * 0.4,
            ground + low + 2.0
        );
    }
    for (t, kind, what) in events {
        let (class, y, h) = match kind {
            Event::Fired => ("review", ground - tall, tall),
            Event::Again => ("you", ground - tall * 1.25, tall * 1.25),
            Event::Talk => ("stacked", ground + 2.0, low),
        };
        let _ = write!(
            s,
            r#"<g class="m {class}"><title>{} {}</title><rect x="{:.1}" y="{y}" width="{w}" height="{h}"/></g>"#,
            time::stamp(*t),
            esc(what),
            x(*t)
        );
    }
    s
}

pub fn time_chart(r: &Row, now: f64) -> Option<(f64, f64, String)> {
    const LABELS: f64 = 74.0;
    let events = events(r);
    let first = events.first()?.0;
    let (w, ground) = (560.0, 50.0);
    let x = |t: f64| LABELS + 6.0 + (w - LABELS - 18.0) * (1.0 - back(now, t));
    let mut s = String::new();
    for (word, y) in [("happened", ground - 14.0), ("discussed", ground + 11.0)] {
        let _ = write!(
            s,
            r#"<text x="{}" y="{y}" text-anchor="end">{word}</text>"#,
            LABELS - 8.0
        );
    }
    for (hours, word) in [
        (1.0, "1h"),
        (24.0, "1d"),
        (168.0, "1w"),
        (720.0, "30d"),
        (4320.0, "180d"),
    ] {
        let at = x(now - hours * 3_600_000.0);
        let _ = write!(
            s,
            r#"<path class="axis" d="M{at:.1} 4V{}"/><text x="{:.1}" y="{}" text-anchor="middle">{word}</text>"#,
            ground + 16.0,
            at,
            ground + 28.0
        );
    }
    s.push_str(&draw_time(
        r,
        &events,
        &x,
        ground,
        x(first),
        x(now),
        (34.0, 7.0, 6.0),
    ));
    Some((w, ground + 34.0, s))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::moves::tests::{next, row};

    pub fn pr(repo: &str, number: u64, on: Option<u64>, verb: Option<Verb>) -> RowPr {
        RowPr {
            pr: Pr {
                owner: "o".into(),
                repo: repo.into(),
                number,
                url: format!("https://github.com/o/{repo}/pull/{number}"),
                title: "PA-1: a <b>".into(),
                author: "me".into(),
                state: PrState::Open,
                ci: Ci::Pass,
                review: Review::Required,
                threads: 0,
                conflict: false,
                base: "main".into(),
                head: "h".into(),
                on_default: on.is_none(),
                reviewers: vec![],
                requested: vec![],
                additions: 1,
                deletions: 1,
                updated_at: String::new(),
            },
            stacked_on: on,
            next: verb,
        }
    }

    #[test]
    fn stacks_read_bottom_up_with_yours_first() {
        let mut r = row(1);
        r.prs = vec![
            pr("a", 3, Some(2), Some(Verb::Stacked)),
            pr("a", 1, None, Some(Verb::Review)),
            pr("a", 2, Some(1), Some(Verb::Stacked)),
            pr("b", 9, None, Some(Verb::Merge)),
            pr("a", 5, None, Some(Verb::Review)),
        ];
        r.next = vec![next(Turn::You, Verb::Merge, "b#9")];
        let n: Vec<Vec<Vec<u64>>> = (stacks(&r).iter())
            .map(|g| {
                g.iter()
                    .map(|s| s.iter().map(|p| p.pr.number).collect())
                    .collect()
            })
            .collect();
        assert_eq!(n, vec![vec![vec![9]], vec![vec![1, 2, 3], vec![5]]]);
    }

    #[test]
    fn a_ring_of_bases_ends() {
        let mut r = row(1);
        r.prs = vec![pr("a", 1, None, None), pr("a", 2, Some(1), None)];
        r.prs[0].stacked_on = None;
        assert_eq!(stacks(&r)[0][0].len(), 2);
    }

    #[test]
    fn a_bar_shows_each_state_by_shape() {
        let plain = pr("a", 1, None, Some(Verb::Review));
        let paths = |p: &RowPr| {
            let s = bar(p, 0.0, 20.0, &SMALL, Tone::Review);
            (s.matches("<path").count(), s.matches("<circle").count(), s)
        };
        assert_eq!((paths(&plain).0, paths(&plain).1), (1, 0));
        let mut p = plain.clone();
        p.pr.ci = Ci::Fail;
        let (n, _, s) = paths(&p);
        assert!(n == 2 && s.contains("fail"), "broken in two: {s}");
        // The two halves stay inside the height of an unbroken bar.
        assert!(s.contains(&format!("{:.1}", 20.0 - SMALL.review)), "{s}");
        p = plain.clone();
        p.pr.threads = 4;
        assert_eq!(paths(&p).1, 1);
        p = plain.clone();
        p.pr.ci = Ci::None;
        assert_eq!(paths(&p).2, paths(&plain).2, "no CI is not a weaker state");
        p.pr.conflict = true;
        assert_ne!(paths(&p).2, paths(&plain).2);
    }

    #[test]
    fn a_row_set_aside_has_no_yellow() {
        let mut r = row(1);
        r.prs = vec![pr("a", 1, None, Some(Verb::Merge))];
        r.next = vec![next(Turn::You, Verb::Merge, "a#1")];
        assert!(strip(&r).unwrap().contains("m you"));
        r.quiet = true;
        assert!(!strip(&r).unwrap().contains("m you"));
    }

    #[test]
    fn the_legend_tells_every_mark_apart() {
        let drawn: std::collections::HashSet<_> = legend().into_iter().map(|(s, _)| s).collect();
        assert_eq!(drawn.len(), 8);
    }

    #[test]
    fn eighteen_prs_fit_their_column() {
        let mut r = row(1);
        r.prs = (1..=18)
            .map(|n| pr("a", n, (n > 1).then(|| n - 1), Some(Verb::Stacked)))
            .collect();
        let s = strip(&r).unwrap();
        let last = s.rsplit(r#"class="ground"#).next().unwrap();
        let right: f64 = last
            .split('H')
            .nth(1)
            .and_then(|t| t.split('"').next()?.parse().ok())
            .unwrap();
        assert!(right <= 128.0, "{right}");
    }

    #[test]
    fn titles_are_escaped() {
        let mut r = row(1);
        r.prs = vec![pr("a", 1, None, Some(Verb::Review))];
        assert!(strip(&r).unwrap().contains("a &lt;b&gt;"));
    }

    #[test]
    fn time_runs_right() {
        let now = 1.8e12;
        let h = |n: f64| back(now, now - n * 3_600_000.0);
        assert_eq!(h(0.0), 0.0);
        assert!(h(1.0) < h(24.0) && h(24.0) < h(700.0));
        assert_eq!(h(1e6), 1.0);
    }
}
