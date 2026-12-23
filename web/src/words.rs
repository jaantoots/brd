//! Word-level diff of two markdown texts, for the doc-to-Jira panel.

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
    let (a, b) = (tokens(old), tokens(new));
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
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
    join(&out)
}

/// Merge neighbours, reading a lone space between two changes as part of them, so a rewritten
/// phrase shows as one deletion and one insertion rather than word by word.
fn join(parts: &[(Side, &str)]) -> Vec<(Side, String)> {
    let mut out: Vec<(Side, String)> = vec![];
    let (mut old, mut new) = (String::new(), String::new());
    let flush = |out: &mut Vec<(Side, String)>, old: &mut String, new: &mut String| {
        for (side, s) in [(Side::Old, old), (Side::New, new)] {
            if !s.is_empty() {
                out.push((side, std::mem::take(s)));
            }
        }
    };
    for (i, (side, t)) in parts.iter().enumerate() {
        match side {
            Side::Old => old.push_str(t),
            Side::New => new.push_str(t),
            Side::Both => {
                let within = *t == " "
                    && !(old.is_empty() && new.is_empty())
                    && parts.get(i + 1).is_some_and(|(s, _)| *s != Side::Both);
                if within {
                    old.push(' ');
                    new.push(' ');
                    continue;
                }
                flush(&mut out, &mut old, &mut new);
                match out.last_mut() {
                    Some((Side::Both, s)) => s.push_str(t),
                    _ => out.push((Side::Both, t.to_string())),
                }
            }
        }
    }
    flush(&mut out, &mut old, &mut new);
    out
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
}
