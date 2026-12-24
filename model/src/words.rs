//! Diffs of two markdown texts, for what a doc changes in Jira.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Both,
    Old,
    New,
}

/// Words, the whitespace between them, and link targets, which are one token however long.
fn tokens(s: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        let end = if rest.starts_with("](") {
            rest.find(')').map_or(rest.len(), |i| i + 1)
        } else if c == '\n' {
            1
        } else if c.is_whitespace() {
            rest.find(|c: char| !c.is_whitespace() || c == '\n')
                .unwrap_or(rest.len())
        } else {
            let word = rest.find(char::is_whitespace).unwrap_or(rest.len());
            rest[..word].find("](").unwrap_or(word)
        };
        let (t, r) = rest.split_at(end);
        out.push(t);
        rest = r;
    }
    out
}

/// Markdown as it reads: paragraphs on one line, no emphasis marks, a link as its text and then
/// `](address)`. What this drops, a round trip through Jira drops or adds too.
pub fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut before = "";
    for line in s.trim().lines().map(str::trim_end) {
        let text = line.trim_start();
        let begins = text.is_empty()
            || text.starts_with(['-', '*', '+', '#', '|', '>'])
            || text.starts_with(|c: char| c.is_ascii_digit()) && text.contains(". ");
        if !out.is_empty() {
            out.push(if begins || before.is_empty() {
                '\n'
            } else {
                ' '
            });
        }
        out.push_str(if begins { line } else { text });
        before = line;
    }
    let mut out = out.replace("**", "").replace('`', "");
    // Each `](` drops the bracket that opened it.
    let mut from = 0;
    while let Some(i) = out[from..].find("](").map(|i| i + from) {
        match out[..i].rfind('[') {
            Some(open) if open >= from => {
                out.remove(open);
                from = i + 1;
            }
            _ => from = i + 2,
        }
    }
    out
}

/// Runs of text that both have, only `old` has, or only `new` has, in reading order.
pub fn diff(old: &str, new: &str) -> Vec<(Side, String)> {
    // By line first, as comparing every word of two long texts takes too much memory.
    let (mut out, mut a, mut b) = (vec![], String::new(), String::new());
    let mut within = |a: &mut String, b: &mut String| {
        let parts = align(&tokens(a), &tokens(b));
        let owned = parts.into_iter().map(|(side, t)| (side, t.to_string()));
        out.extend(owned);
        a.clear();
        b.clear();
    };
    for (side, line) in lines(old, new) {
        match side {
            Side::Old => a.push_str(line),
            Side::New => b.push_str(line),
            Side::Both => {
                within(&mut a, &mut b);
                (a, b) = (line.into(), line.into());
                within(&mut a, &mut b);
            }
        }
    }
    within(&mut a, &mut b);
    join(&out)
}

/// The same by whole lines.
pub fn lines<'a>(old: &'a str, new: &'a str) -> Vec<(Side, &'a str)> {
    let split = |s: &'a str| s.split_inclusive('\n').collect::<Vec<_>>();
    align(&split(old), &split(new))
}

fn align<'a>(a: &[&'a str], b: &[&'a str]) -> Vec<(Side, &'a str)> {
    let head = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let tail = (a[head..].iter().rev())
        .zip(b[head..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (x, y) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    let mut lcs = vec![vec![0u32; y.len() + 1]; x.len() + 1];
    for i in (0..x.len()).rev() {
        for j in (0..y.len()).rev() {
            lcs[i][j] = if x[i] == y[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let mut out: Vec<(Side, &str)> = a[..head].iter().map(|t| (Side::Both, *t)).collect();
    let (mut i, mut j) = (0, 0);
    while i < x.len() || j < y.len() {
        if i < x.len() && j < y.len() && x[i] == y[j] {
            out.push((Side::Both, x[i]));
            i += 1;
            j += 1;
        } else if j == y.len() || (i < x.len() && lcs[i + 1][j] >= lcs[i][j + 1]) {
            out.push((Side::Old, x[i]));
            i += 1;
        } else {
            out.push((Side::New, y[j]));
            j += 1;
        }
    }
    out.extend(a[a.len() - tail..].iter().map(|t| (Side::Both, *t)));
    out
}

/// Merge neighbours, reading a few words left between two larger changes as part of them: a
/// rewritten sentence is one deletion and one insertion, not a sieve.
fn join(parts: &[(Side, String)]) -> Vec<(Side, String)> {
    // Alternating: what stayed, then what changed there as (old, new).
    let mut runs: Vec<(String, String, String)> = vec![Default::default()];
    for (side, t) in parts {
        let last = runs.last_mut().expect("starts with one");
        match side {
            Side::Old => last.1.push_str(t),
            Side::New => last.2.push_str(t),
            Side::Both if last.1.is_empty() && last.2.is_empty() => last.0.push_str(t),
            Side::Both => runs.push((t.to_string(), String::new(), String::new())),
        }
    }
    let size = |r: &(String, String, String)| r.1.len().max(r.2.len());
    let mut i = 1;
    while i < runs.len() {
        let stayed = runs[i].0.len();
        let small = !runs[i].0.contains('\n') && stayed <= size(&runs[i]).min(size(&runs[i - 1]));
        if small {
            let (both, old, new) = runs.remove(i);
            let before = &mut runs[i - 1];
            before.1.push_str(&both);
            before.1.push_str(&old);
            before.2.push_str(&both);
            before.2.push_str(&new);
        } else {
            i += 1;
        }
    }
    (runs.into_iter())
        .flat_map(|(both, old, new)| [(Side::Both, both), (Side::Old, old), (Side::New, new)])
        .filter(|(_, s)| !s.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use Side::*;

    fn d(a: &str, b: &str) -> Vec<(Side, String)> {
        diff(a, b)
    }

    #[test]
    fn words() {
        assert_eq!(
            d("the cat sat", "the dog sat down"),
            [
                (Both, "the ".into()),
                (Old, "cat".into()),
                (New, "dog".into()),
                (Both, " sat".into()),
                (New, " down".into())
            ]
        );
        assert_eq!(d("", "a b"), [(New, "a b".into())]);
        assert_eq!(d("same", "same"), [(Both, "same".into())]);
    }

    #[test]
    fn a_rewritten_phrase_is_one_change() {
        assert_eq!(
            d("x one two y", "x three four y"),
            [
                (Both, "x ".into()),
                (Old, "one two".into()),
                (New, "three four".into()),
                (Both, " y".into())
            ]
        );
    }

    #[test]
    fn a_word_left_between_changes_goes_with_them() {
        let got = d(
            "start alpha beta the gamma delta end",
            "start one two three the four five six end",
        );
        assert_eq!(got.iter().filter(|(s, _)| *s == Both).count(), 2, "{got:?}");
        assert_eq!(got.len(), 4);
    }

    #[test]
    fn a_link_target_is_one_token() {
        assert_eq!(
            tokens("a [b c](http://x/ y).\n"),
            ["a", " ", "[b", " ", "c", "](http://x/ y)", ".", "\n"]
        );
    }

    #[test]
    fn markdown_as_it_reads() {
        let s = "**A** `b` [c](http://d)\ne [f\ng](h).\n\n- one\n- two\nstill two\n";
        let want = "A b c](http://d) e f g](h).\n\n- one\n- two still two";
        assert_eq!(plain(s), want);
        assert_eq!(plain("a](b) c"), "a](b) c");
    }

    #[test]
    fn nothing_is_lost() {
        let (a, b) = ("p q\n\nr  s [t](u)", "p\nq r s [t](v) w");
        let got = d(a, b);
        let side = |keep: Side| -> String {
            (got.iter().filter(|(s, _)| *s == Both || *s == keep))
                .map(|(_, t)| t.as_str())
                .collect()
        };
        assert_eq!(side(Old), a);
        assert_eq!(side(New), b);
    }

    #[test]
    fn lines_that_moved_or_went_show() {
        let sides = |a, b| lines(a, b).iter().map(|l| l.0).collect::<Vec<_>>();
        assert_eq!(sides("a\nb\n", "b\na\n"), [Old, Both, New]);
        assert_eq!(sides("a\na\n", "a\n"), [Both, Old]);
    }
}
