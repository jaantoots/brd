use comrak::{Options, markdown_to_html};
use js_sys::Date;
use wasm_bindgen::JsValue;

/// Render GitHub-flavored markdown. Raw HTML is shown as text and unsafe link schemes are
/// dropped, so the output is safe to use as `inner_html`.
pub fn render_markdown(src: &str) -> String {
    let mut o = Options::default();
    o.extension.table = true;
    o.extension.strikethrough = true;
    o.extension.autolink = true;
    o.extension.tasklist = true;
    o.render.hardbreaks = true;
    o.render.escape = true;
    // Everything from the source is escaped, so `<a href=` can only be a rendered link.
    markdown_to_html(src, &o).replace(
        "<a href=",
        r#"<a target="_blank" rel="noopener noreferrer" href="#,
    )
}

pub fn rel_time(iso: &str) -> String {
    let t = Date::parse(iso);
    if t.is_nan() {
        return iso.to_string();
    }
    let s = ((Date::now() - t) / 1000.0).round();
    if s < 45.0 {
        return "just now".into();
    }
    let m = (s / 60.0).round();
    if m < 60.0 {
        return format!("{m}m ago");
    }
    let h = (m / 60.0).round();
    if h < 24.0 {
        return format!("{h}h ago");
    }
    let d = (h / 24.0).round();
    if d < 30.0 {
        return format!("{d}d ago");
    }
    Date::new(&t.into())
        .to_locale_date_string("default", &JsValue::UNDEFINED)
        .into()
}

pub fn full_time(iso: &str) -> String {
    let t = Date::parse(iso);
    if t.is_nan() {
        return iso.to_string();
    }
    Date::new(&t.into())
        .to_locale_string("default", &JsValue::UNDEFINED)
        .into()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    Same,
    Add,
    Del,
}

/// Line-level LCS diff; inputs are small (descriptions/notes).
pub fn line_diff<'a>(a: &'a str, b: &'a str) -> Vec<(Op, &'a str)> {
    let lines = |s: &'a str| -> Vec<&'a str> {
        if s.is_empty() {
            vec![]
        } else {
            s.split('\n').collect()
        }
    };
    let (x, y) = (lines(a), lines(b));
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
    let mut out = vec![];
    let (mut i, mut j) = (0, 0);
    while i < x.len() && j < y.len() {
        if x[i] == y[j] {
            out.push((Op::Same, x[i]));
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            out.push((Op::Del, x[i]));
            i += 1;
        } else {
            out.push((Op::Add, y[j]));
            j += 1;
        }
    }
    out.extend(x[i..].iter().map(|l| (Op::Del, *l)));
    out.extend(y[j..].iter().map(|l| (Op::Add, *l)));
    out
}

pub fn slugify(s: &str) -> String {
    s.to_lowercase()
        .split(|c: char| !c.is_ascii_lowercase() && !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_is_safe_and_gfm() {
        let html = render_markdown("<script>x</script>\n\na <img src=x onerror=y> `<a href=q>`");
        assert!(
            !html.contains("<script") && !html.contains("<img"),
            "{html}"
        );
        assert!(html.contains("&lt;script&gt;"), "{html}");
        assert_eq!(html.matches("<a ").count(), 0, "{html}");
        let html = render_markdown("[x](javascript:alert(1))");
        assert!(!html.contains("javascript"), "{html}");

        let html = render_markdown("see https://e.com/a\nnext\n\n- [x] done\n\n|a|\n|-|\n|b|");
        assert!(
            html.contains(
                r#"<a target="_blank" rel="noopener noreferrer" href="https://e.com/a">"#
            ),
            "{html}"
        );
        assert!(html.contains("<br"), "{html}");
        assert!(
            html.contains("checkbox") && html.contains("<table>"),
            "{html}"
        );
    }

    #[test]
    fn diff_lines() {
        use Op::*;
        assert_eq!(
            line_diff("a\nb\nc", "a\nx\nc\nd"),
            [(Same, "a"), (Del, "b"), (Add, "x"), (Same, "c"), (Add, "d")]
        );
        assert_eq!(line_diff("", "a"), [(Add, "a")]);
    }

    #[test]
    fn slugs() {
        assert_eq!(slugify("  Payments: migration! 2 "), "payments-migration-2");
        assert_eq!(slugify("—"), "");
    }
}
