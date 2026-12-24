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

/// Comments on GitHub: they have tags for layout, and notes to machines, which only go.
pub fn github(src: &str) -> String {
    let mut o = Options::default();
    o.extension.table = true;
    o.extension.strikethrough = true;
    o.extension.autolink = true;
    o.extension.tasklist = true;
    o.render.hardbreaks = true;
    markdown_to_html(src, &o)
        .replace("<!-- raw HTML omitted -->", "")
        .replace(
            "<a href=",
            r#"<a tabindex="-1" target="_blank" rel="noopener noreferrer" href="#,
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn githubs_tags_go_and_their_text_stays() {
        let h = github("<!-- bot -->\n\n<sub>small</sub> <script>x</script>\n\n[a](javascript:x)");
        assert!(
            h.contains("small") && !h.contains("<s") && !h.contains("bot"),
            "{h}"
        );
        assert!(!h.contains("javascript"), "{h}");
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
