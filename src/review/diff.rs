//! Reads `git diff`, and gives each changed line an id that outlives a push.
//!
//! The id is a hash of the path, the side, the text and the lines next to it on the same side,
//! never of the position. So a rebase or a hunk that splits changes nothing, an edited line is new
//! together with its two neighbours, and a change that is reverted and made again comes back as
//! you left it.
//!
//! phunk made the marks that were imported, so the ids have to stay those it computes.

use std::collections::HashMap;

use brd_model::review::*;
use sha1::{Digest, Sha1};

pub fn sha1(s: &str) -> String {
    let mut out = String::with_capacity(40);
    for b in Sha1::digest(s.as_bytes()) {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// A path as git quotes it: `"a/foo\tbar"`.
fn unquote(p: &str) -> String {
    let Some(body) = p.strip_prefix('"').and_then(|p| p.strip_suffix('"')) else {
        return p.into();
    };
    let mut out = vec![];
    let mut rest = body.bytes().peekable();
    while let Some(b) = rest.next() {
        if b != b'\\' {
            out.push(b);
            continue;
        }
        let Some(c) = rest.next() else { break };
        out.push(match c {
            b'a' => 7,
            b'b' => 8,
            b't' => 9,
            b'n' => 10,
            b'v' => 11,
            b'f' => 12,
            b'r' => 13,
            b'0'..=b'7' => {
                let mut n = u32::from(c - b'0');
                for _ in 0..2 {
                    if let Some(d) = rest.next_if(|d| (b'0'..=b'7').contains(d)) {
                        n = n * 8 + u32::from(d - b'0');
                    }
                }
                n as u8
            }
            c => c,
        });
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn strip(p: &str, prefix: &str) -> String {
    let u = unquote(p.strip_suffix('\t').unwrap_or(p));
    u.strip_prefix(prefix).map(String::from).unwrap_or(u)
}

/// The paths in `diff --git a/X b/Y`, for a section that names them nowhere else. Both are the
/// same there: a rename has lines of its own.
fn header_paths(rest: &str) -> Option<(String, String)> {
    let (a, b) = if rest.starts_with('"') {
        let mut end = 1;
        let bytes = rest.as_bytes();
        while *bytes.get(end)? != b'"' {
            end += if bytes[end] == b'\\' { 2 } else { 1 };
        }
        (rest.get(..=end)?, rest.get(end + 2..)?)
    } else {
        let half = rest.len() / 2;
        match (rest.get(..half), rest.get(half + 1..)) {
            (Some(a), Some(b)) if a.get(2..) == b.get(2..) => (a, b),
            _ => {
                let at = rest.rfind(" b/")?;
                (&rest[..at], &rest[at + 1..])
            }
        }
    };
    Some((strip(a, "a/"), strip(b, "b/")))
}

/// `@@ -1,2 +3,4 @@ section`
fn hunk(line: &str) -> Option<Hunk> {
    let (ranges, section) = line.strip_prefix("@@ -")?.split_once(" @@")?;
    let (old, new) = ranges.split_once(" +")?;
    let range = |r: &str| -> Option<(u32, u32)> {
        match r.split_once(',') {
            Some((a, n)) => Some((a.parse().ok()?, n.parse().ok()?)),
            None => Some((r.parse().ok()?, 1)),
        }
    };
    let ((old_start, old_lines), (new_start, new_lines)) = (range(old)?, range(new)?);
    Some(Hunk {
        old_start,
        old_lines,
        new_start,
        new_lines,
        section: section.strip_prefix(' ').unwrap_or(section).into(),
        lines: vec![],
    })
}

#[derive(Default)]
struct Section {
    file: FileDiff,
    old_path: Option<String>,
    new_path: Option<String>,
    header: Option<(String, String)>,
}

pub fn parse(text: &str) -> Result<Vec<FileDiff>, String> {
    let mut all: Vec<Section> = vec![];
    // Lines still to come in the hunk, and the numbers they get.
    let (mut old_left, mut new_left, mut old, mut new) = (0, 0, 0, 0);
    for line in text.strip_suffix('\n').unwrap_or(text).split('\n') {
        if let Some(rest) = line.strip_prefix("diff --git ")
            && (old_left, new_left) == (0, 0)
        {
            all.push(Section {
                header: header_paths(rest),
                ..Default::default()
            });
            continue;
        }
        let Some(cur) = all.last_mut() else { continue };
        let f = &mut cur.file;
        if let Some(h) = f.hunks.last_mut() {
            if line.starts_with('\\') {
                if let Some(l) = h.lines.last_mut() {
                    l.noeol = true;
                }
                continue;
            }
            if (old_left, new_left) != (0, 0) {
                let (kind, text) = match line.as_bytes().first() {
                    Some(b' ') => (Kind::Context, &line[1..]),
                    Some(b'-') => (Kind::Old, &line[1..]),
                    Some(b'+') => (Kind::New, &line[1..]),
                    None => (Kind::Context, ""),
                    _ => return Err("cannot read git's diff: a line has no side".into()),
                };
                let mut l = DiffLine {
                    kind,
                    old: None,
                    new: None,
                    text: text.into(),
                    noeol: false,
                    id: String::new(),
                };
                if kind != Kind::New {
                    l.old = Some(old);
                    old += 1;
                    old_left = u32::saturating_sub(old_left, 1);
                }
                if kind != Kind::Old {
                    l.new = Some(new);
                    new += 1;
                    new_left = u32::saturating_sub(new_left, 1);
                }
                h.lines.push(l);
                continue;
            }
        }
        if let Some(h) = hunk(line) {
            (old, new) = (h.old_start, h.new_start);
            (old_left, new_left) = (h.old_lines, h.new_lines);
            f.hunks.push(h);
            continue;
        }
        let after = |p: &str| line.strip_prefix(p);
        if let Some(p) = after("--- ") {
            if p != "/dev/null" {
                cur.old_path = Some(strip(p, "a/"));
            }
        } else if let Some(p) = after("+++ ") {
            if p != "/dev/null" {
                cur.new_path = Some(strip(p, "b/"));
            }
        } else if let Some(p) = after("rename from ") {
            (cur.old_path, f.status) = (Some(unquote(p)), FileStatus::Renamed);
        } else if let Some(p) = after("rename to ") {
            (cur.new_path, f.status) = (Some(unquote(p)), FileStatus::Renamed);
        } else if let Some(p) = after("copy from ") {
            (cur.old_path, f.status) = (Some(unquote(p)), FileStatus::Copied);
        } else if let Some(p) = after("copy to ") {
            (cur.new_path, f.status) = (Some(unquote(p)), FileStatus::Copied);
        } else if let Some(m) = after("new file mode ") {
            (f.new_mode, f.status) = (Some(m.into()), FileStatus::Added);
        } else if let Some(m) = after("deleted file mode ") {
            (f.old_mode, f.status) = (Some(m.into()), FileStatus::Deleted);
        } else if let Some(m) = after("old mode ") {
            f.old_mode = Some(m.into());
        } else if let Some(m) = after("new mode ") {
            f.new_mode = Some(m.into());
        } else if let Some(i) = after("index ") {
            let (shas, mode) = i.split_once(' ').map_or((i, None), |(s, m)| (s, Some(m)));
            if let Some((a, b)) = shas.split_once("..") {
                let real = |s: &str| (!s.bytes().all(|b| b == b'0')).then(|| s.to_string());
                (f.old_sha, f.new_sha) = (real(a), real(b));
            }
            if let Some(m) = mode {
                (f.old_mode, f.new_mode) = (Some(m.into()), Some(m.into()));
            }
        } else if line.starts_with("Binary files ") || line == "GIT binary patch" {
            f.binary = true;
        }
    }
    Ok(all.into_iter().map(finish).collect())
}

fn finish(s: Section) -> FileDiff {
    let mut f = s.file;
    let (header_old, header_new) = s.header.unzip();
    let moved = matches!(f.status, FileStatus::Renamed | FileStatus::Copied);
    let old_path = s.old_path.clone().or(header_old.clone()).filter(|_| moved);
    let first = if f.status == FileStatus::Deleted {
        s.old_path.clone()
    } else {
        s.new_path.clone()
    };
    f.path = (first.or(s.new_path).or(s.old_path))
        .or(header_new)
        .or(header_old)
        .unwrap_or_else(|| "?".into());
    for l in f.hunks.iter().flat_map(|h| &h.lines) {
        match l.kind {
            Kind::New => f.additions += 1,
            Kind::Old => f.deletions += 1,
            Kind::Context => {}
        }
    }
    name_lines(&f.path, &mut f.hunks);
    let remoded = f.old_mode.is_some() && f.new_mode.is_some() && f.old_mode != f.new_mode;
    // A new mode is there to review even beside changed lines.
    if f.additions + f.deletions == 0 || remoded || f.binary {
        let opt = |o: &Option<String>| o.clone().unwrap_or_default();
        // As JavaScript prints a missing one.
        let sha = |o: &Option<String>| o.clone().unwrap_or_else(|| "undefined".into());
        let blobs = if f.binary {
            format!("{}:{}", sha(&f.old_sha), sha(&f.new_sha))
        } else {
            String::new()
        };
        let parts = [
            "meta".into(),
            f.status.name().into(),
            opt(&old_path),
            f.path.clone(),
            opt(&f.old_mode),
            opt(&f.new_mode),
            blobs,
        ];
        f.meta_id = format!("m{}", &sha1(&parts.join("\0"))[..15]);
    }
    f.old_path = old_path.filter(|p| *p != f.path);
    f
}

/// Lines alike together with this many on either side are told apart by their order.
const WIDEST: usize = 6;

/// One line on either side goes into an id. More do where that leaves two alike, as a mark must
/// not pass to a line that wasn't looked at.
fn name_lines(path: &str, hunks: &mut [Hunk]) {
    struct Changed {
        /// Hunk and line.
        at: (usize, usize),
        /// Its side of the hunk, and its place there.
        side: usize,
        i: usize,
    }
    let text = |l: &DiffLine| serde_json::json!([l.text, l.noeol]).to_string();
    let mut sides: Vec<Vec<String>> = vec![];
    let mut left: Vec<Changed> = vec![];
    for (hi, h) in hunks.iter().enumerate() {
        let (mut old, mut new) = (vec![], vec![]);
        for (li, l) in h.lines.iter().enumerate() {
            let at = (hi, li);
            let t = text(l);
            match l.kind {
                Kind::Old => left.push(Changed {
                    at,
                    side: hi * 2,
                    i: old.len(),
                }),
                Kind::New => left.push(Changed {
                    at,
                    side: hi * 2 + 1,
                    i: new.len(),
                }),
                Kind::Context => {}
            }
            if l.kind != Kind::New {
                old.push(t.clone());
            }
            if l.kind != Kind::Old {
                new.push(t);
            }
        }
        sides.push(old);
        sides.push(new);
    }
    let id = |c: &Changed, r: usize| {
        let side = &sides[c.side];
        let near = |i: Option<usize>| i.and_then(|i| side.get(i)).map_or("-", |s| s.as_str());
        let sign = if c.side.is_multiple_of(2) { "-" } else { "+" };
        let mut parts = vec![path, sign, near(Some(c.i))];
        for d in 1..=r {
            parts.push(near(c.i.checked_sub(d)));
            parts.push(near(Some(c.i + d)));
        }
        sha1(&parts.join("\n"))[..16].to_string()
    };
    for r in 1..=WIDEST {
        let mut alike: HashMap<String, u32> = HashMap::new();
        let named: Vec<(Changed, String)> = (left.drain(..))
            .map(|c| {
                let id = id(&c, r);
                *alike.entry(id.clone()).or_default() += 1;
                (c, id)
            })
            .collect();
        let mut nth: HashMap<String, u32> = HashMap::new();
        for (c, id) in named {
            let again = alike[&id] > 1;
            let n = nth.entry(id.clone()).or_default();
            let line = &mut hunks[c.at.0].lines[c.at.1];
            line.id = if again && r == WIDEST && *n > 0 {
                format!("{id}.{n}")
            } else {
                id
            };
            *n += 1;
            if again && r < WIDEST {
                left.push(c);
            }
        }
        if left.is_empty() {
            break;
        }
    }
}

#[cfg(test)]
#[path = "diff_tests.rs"]
mod tests;
