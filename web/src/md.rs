//! Markdown from docs, tickets and briefs, as HTML that is safe to insert.

use comrak::{Options, markdown_to_html};

/// Raw HTML is shown as text and unsafe link schemes are dropped. `breaks` keeps line breaks, for
/// text typed as lines; docs are wrapped at a column, so theirs mean nothing.
pub fn html(src: &str, breaks: bool) -> String {
    let mut o = Options::default();
    o.extension.table = true;
    o.extension.strikethrough = true;
    o.extension.autolink = true;
    o.extension.tasklist = true;
    o.render.hardbreaks = breaks;
    o.render.escape = true;
    // Everything from the source is escaped, so `<a href=` can only be a rendered link.
    markdown_to_html(src, &o).replace(
        "<a href=",
        r#"<a tabindex="-1" target="_blank" rel="noopener noreferrer" href="#,
    )
}

/// Comments on GitHub, which may use tags for layout: those go, and what is in them stays.
pub fn github(src: &str) -> String {
    html(&untagged(src), true)
}

fn untagged(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut rest = src;
    while let Some(i) = rest.find(['<', '`', '~']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // Code is as it was written, up to as many of the marks as it began with.
        if let Some(mark) = rest.chars().next().filter(|c| *c != '<') {
            let ticks = &rest[..rest.len() - rest.trim_start_matches(mark).len()];
            // Fewer of these strike text out.
            let code = mark == '`' || ticks.len() > 2;
            let end = rest[ticks.len()..].find(ticks).filter(|_| code);
            let end = end.map_or(ticks.len(), |e| {
                // A fence can end with more of them.
                let after = &rest[e + 2 * ticks.len()..];
                rest.len() - after.trim_start_matches(mark).len()
            });
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        if let Some(note) = rest.strip_prefix("<!--") {
            rest = note.split_once("-->").map_or("", |(_, after)| after);
            continue;
        }
        let tag = rest.find('>').map(|end| (&rest[1..end], &rest[end + 1..]));
        let put = tag.and_then(|(tag, _)| instead(tag));
        match (put, tag) {
            (Some(put), Some((_, after))) => {
                out.push_str(put);
                rest = after;
            }
            // Not a tag, or not one we know: a type, say.
            _ => {
                out.push('<');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// What stands for one of the tags that GitHub allows.
fn instead(tag: &str) -> Option<&'static str> {
    let name = tag.trim_start_matches('/');
    let end = name.find(|c: char| !c.is_ascii_alphanumeric());
    // An address in brackets is no tag.
    if end.is_some_and(|i| !name[i..].starts_with([' ', '\n', '\r', '\t', '/'])) {
        return None;
    }
    Some(
        match name[..end.unwrap_or(name.len())].to_lowercase().as_str() {
            "summary" if tag.starts_with('/') => "**\n\n",
            "summary" => "\n\n**",
            "details" | "p" | "div" | "table" | "thead" | "tbody" | "tr" | "ul" | "ol"
            | "blockquote" | "h1" | "h2" | "h3" | "h4" | "hr" | "pre" | "picture" => "\n\n",
            "li" if !tag.starts_with('/') => "\n- ",
            "br" => "\n",
            "td" | "th" => " ",
            "img" => "(image)",
            "li" | "a" | "sub" | "sup" | "b" | "i" | "em" | "strong" | "code" | "kbd" | "span"
            | "source" | "ins" | "del" | "s" | "q" | "samp" | "var" => "",
            _ => return None,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn githubs_tags_go_and_their_text_stays() {
        let h = github("<!-- bot -->\n<sub>small</sub> <script>x</script>\n\n[a](javascript:x)");
        assert!(
            h.contains("small") && !h.contains("<s") && !h.contains("bot"),
            "{h}"
        );
        assert!(!h.contains("javascript:"), "{h}");
        let h = github("<div>Blocking</div>\n<details><summary>Why</summary>hidden</details>");
        assert!(
            h.contains("Blocking") && h.contains("<strong>Why</strong>"),
            "{h}"
        );
        assert!(h.contains("hidden"), "{h}");
        assert!(github("<p>one</p>\n\ntwo").contains("one"));
        let h = github("a `<div>` and Vec<T>\n\n```\n<p>x</p>\n```\n<img src=x onerror=y>");
        assert!(
            h.contains("&lt;div&gt;") && h.contains("Vec&lt;T&gt;"),
            "{h}"
        );
        assert!(h.contains("&lt;p&gt;x") && !h.contains("onerror"), "{h}");
        let h = github("~~~\n<p>é</p>\n~~~\n~~<b>old</b>~~ <a@example.com>");
        assert!(
            h.contains("&lt;p&gt;é") && h.contains("<del>old</del>"),
            "{h}"
        );
        assert!(h.contains("a@example.com"), "{h}");
        let h = github("~~~\na\n~~~~~~\n<p>b</p>\n\n~~~\nc\n~~~");
        assert!(!h.contains("&lt;p"), "{h}");
    }

    #[test]
    fn is_safe_and_github_flavoured() {
        let h = html(
            "<script>x</script>\n\na <img src=x onerror=y> `<a href=q>`",
            true,
        );
        assert!(!h.contains("<script") && !h.contains("<img"), "{h}");
        assert_eq!(h.matches("<a ").count(), 0, "{h}");
        assert!(!html("[x](javascript:alert(1))", true).contains("javascript"));
        let h = html("see https://e.com/a\nnext\n\n|a|\n|-|\n|b|", true);
        assert!(
            h.contains(r#"rel="noopener noreferrer" href="https://e.com/a""#),
            "{h}"
        );
        assert!(h.contains("<br") && h.contains("<table>"), "{h}");
        assert!(!html("a\nb", false).contains("<br"));
    }
}
