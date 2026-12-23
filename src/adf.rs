//! Markdown to and from Jira's document format (ADF).

use comrak::nodes::{AstNode, ListType, NodeValue};
use comrak::{Arena, Options, parse_document};
use serde_json::{Value, json};

/// A document's text, where a single line break is only where the source was wrapped.
pub fn from_markdown(src: &str) -> Value {
    convert(src, false)
}

/// Text typed as a message, where a line break is meant.
pub fn from_message(src: &str) -> Value {
    convert(src, true)
}

fn convert(src: &str, hardbreaks: bool) -> Value {
    let arena = Arena::new();
    let mut o = Options::default();
    o.extension.table = true;
    o.extension.strikethrough = true;
    o.extension.autolink = true;
    let root = parse_document(&arena, src, &o);
    if hardbreaks {
        for n in root.descendants() {
            let mut data = n.data.borrow_mut();
            if matches!(data.value, NodeValue::SoftBreak) {
                data.value = NodeValue::LineBreak;
            }
        }
    }
    json!({"type": "doc", "version": 1, "content": blocks(root)})
}

fn blocks<'a>(node: &'a AstNode<'a>) -> Vec<Value> {
    node.children().flat_map(block).collect()
}

fn block<'a>(node: &'a AstNode<'a>) -> Vec<Value> {
    let paragraph = |n: &'a AstNode<'a>| {
        let inline = inlines(n, &[]);
        if inline.is_empty() {
            vec![]
        } else {
            vec![json!({"type": "paragraph", "content": inline})]
        }
    };
    let value = &node.data.borrow().value;
    match value {
        NodeValue::Paragraph => paragraph(node),
        NodeValue::Heading(h) => {
            vec![
                json!({"type": "heading", "attrs": {"level": h.level}, "content": inlines(node, &[])}),
            ]
        }
        NodeValue::ThematicBreak(_) => vec![json!({"type": "rule"})],
        NodeValue::BlockQuote => vec![json!({"type": "blockquote", "content": blocks(node)})],
        NodeValue::CodeBlock(c) => {
            let lang = c.info.split_whitespace().next().unwrap_or("");
            let attrs = if lang.is_empty() {
                json!({})
            } else {
                json!({"language": lang})
            };
            let text = c.literal.trim_end_matches('\n');
            let content = if text.is_empty() {
                vec![]
            } else {
                vec![json!({"type": "text", "text": text})]
            };
            vec![json!({"type": "codeBlock", "attrs": attrs, "content": content})]
        }
        NodeValue::List(l) => {
            let kind = match l.list_type {
                ListType::Bullet => "bulletList",
                ListType::Ordered => "orderedList",
            };
            let items: Vec<Value> = node
                .children()
                .map(|i| {
                    let mut content = blocks(i);
                    if content.is_empty() {
                        content.push(json!({"type": "paragraph", "content": []}));
                    }
                    json!({"type": "listItem", "content": content})
                })
                .collect();
            vec![json!({"type": kind, "content": items})]
        }
        NodeValue::Table(_) => {
            let rows: Vec<Value> = node
                .children()
                .map(|row| {
                    let head =
                        matches!(&row.data.borrow().value, NodeValue::TableRow(r) if r.header);
                    let kind = if head { "tableHeader" } else { "tableCell" };
                    let cells: Vec<Value> = row
                        .children()
                        .map(|c| {
                            json!({"type": kind, "attrs": {}, "content":
                                [{"type": "paragraph", "content": inlines(c, &[])}]})
                        })
                        .collect();
                    json!({"type": "tableRow", "content": cells})
                })
                .collect();
            vec![json!({"type": "table", "content": rows})]
        }
        NodeValue::HtmlBlock(h) => {
            let text = h.literal.trim();
            if text.is_empty() || text.starts_with("<!--") {
                vec![]
            } else {
                vec![json!({"type": "paragraph", "content": [{"type": "text", "text": text}]})]
            }
        }
        _ => blocks(node),
    }
}

fn inlines<'a>(node: &'a AstNode<'a>, marks: &[Value]) -> Vec<Value> {
    let text = |s: &str, marks: &[Value]| {
        if s.is_empty() {
            vec![]
        } else if marks.is_empty() {
            vec![json!({"type": "text", "text": s})]
        } else {
            vec![json!({"type": "text", "text": s, "marks": marks})]
        }
    };
    let with = |m: Value| {
        let mut v = marks.to_vec();
        v.push(m);
        v
    };
    node.children()
        .flat_map(|n| match &n.data.borrow().value {
            NodeValue::Text(t) => text(t, marks),
            NodeValue::Code(c) => {
                // ADF allows only a link beside code.
                let mut m: Vec<Value> = marks
                    .iter()
                    .filter(|m| m["type"] == "link")
                    .cloned()
                    .collect();
                m.push(json!({"type": "code"}));
                text(&c.literal, &m)
            }
            NodeValue::SoftBreak => text(" ", marks),
            NodeValue::LineBreak => vec![json!({"type": "hardBreak"})],
            NodeValue::Strong(_) => inlines(n, &with(json!({"type": "strong"}))),
            NodeValue::Emph(_) => inlines(n, &with(json!({"type": "em"}))),
            NodeValue::Strikethrough(_) => inlines(n, &with(json!({"type": "strike"}))),
            NodeValue::Link(l) if l.url.starts_with("http") || l.url.starts_with("mailto:") => {
                inlines(n, &with(json!({"type": "link", "attrs": {"href": l.url}})))
            }
            NodeValue::HtmlInline(h) => text(h, marks),
            _ => inlines(n, marks),
        })
        .collect()
}

pub fn to_markdown(doc: &Value) -> String {
    let mut out = String::new();
    write_blocks(doc, "", &mut out);
    out.trim().to_string()
}

fn content(n: &Value) -> impl Iterator<Item = &Value> {
    n["content"].as_array().into_iter().flatten()
}

fn write_blocks(n: &Value, indent: &str, out: &mut String) {
    for b in content(n) {
        write_block(b, indent, out);
    }
}

fn write_block(b: &Value, indent: &str, out: &mut String) {
    let line = |out: &mut String, s: &str| {
        for (i, l) in s.split('\n').enumerate() {
            if i > 0 || !out.ends_with("- ") && !out.ends_with(". ") {
                out.push_str(indent);
            }
            out.push_str(l);
            out.push('\n');
        }
    };
    match b["type"].as_str().unwrap_or_default() {
        "paragraph" => {
            line(out, &spans(b));
            out.push('\n');
        }
        "heading" => {
            let level = b["attrs"]["level"].as_u64().unwrap_or(1).clamp(1, 6) as usize;
            line(out, &format!("{} {}", "#".repeat(level), spans(b)));
            out.push('\n');
        }
        "rule" => out.push_str("---\n\n"),
        "codeBlock" => {
            let lang = b["attrs"]["language"].as_str().unwrap_or("");
            line(out, &format!("```{lang}\n{}\n```", spans(b)));
            out.push('\n');
        }
        kind @ ("bulletList" | "orderedList") => {
            // A list inside an item follows its paragraph without a gap.
            if !indent.is_empty() && out.ends_with("\n\n") {
                out.pop();
            }
            for (i, item) in content(b).enumerate() {
                let mark = if kind == "bulletList" {
                    "- ".to_string()
                } else {
                    format!("{}. ", i + 1)
                };
                out.push_str(indent);
                out.push_str(&mark);
                let mut inner = String::from(&mark);
                write_blocks(
                    item,
                    &format!("{indent}{}", " ".repeat(mark.len())),
                    &mut inner,
                );
                out.push_str(inner[mark.len()..].trim_end());
                out.push('\n');
            }
            out.push('\n');
        }
        "blockquote" => {
            let mut inner = String::new();
            write_blocks(b, "", &mut inner);
            for l in inner.trim_end().lines() {
                line(out, format!("> {l}").trim_end());
            }
            out.push('\n');
        }
        "table" => {
            for (i, row) in content(b).enumerate() {
                let cells: Vec<String> = content(row)
                    .map(|c| {
                        let mut s = String::new();
                        write_blocks(c, "", &mut s);
                        s.split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ")
                            .replace('|', "\\|")
                    })
                    .collect();
                line(out, &format!("| {} |", cells.join(" | ")));
                if i == 0 {
                    line(out, &format!("|{}", " --- |".repeat(cells.len())));
                }
            }
            out.push('\n');
        }
        "mediaSingle" | "mediaGroup" => line(out, "*(attachment)*\n"),
        // Panels, expands, layouts and whatever comes next: keep the words.
        _ if b["content"].is_array() => write_blocks(b, indent, out),
        _ => {
            let s = span(b);
            if !s.is_empty() {
                line(out, &s);
                out.push('\n');
            }
        }
    }
}

fn spans(n: &Value) -> String {
    content(n).map(span).collect()
}

fn span(n: &Value) -> String {
    let attr = |k: &str| n["attrs"][k].as_str().unwrap_or_default().to_string();
    match n["type"].as_str().unwrap_or_default() {
        "text" => {
            let mut s = n["text"].as_str().unwrap_or_default().to_string();
            let marks: Vec<&Value> = n["marks"].as_array().into_iter().flatten().collect();
            let has = |k: &str| marks.iter().any(|m| m["type"] == k);
            let (pre, core, post) = {
                let core = s.trim();
                let at = s.len() - s.trim_start().len();
                (
                    s[..at].to_string(),
                    core.to_string(),
                    s[at + core.len()..].to_string(),
                )
            };
            if core.is_empty() {
                return s;
            }
            s = core;
            for (kind, wrap) in [
                ("code", "`"),
                ("strike", "~~"),
                ("em", "*"),
                ("strong", "**"),
            ] {
                if has(kind) {
                    s = format!("{wrap}{s}{wrap}");
                }
            }
            if let Some(href) = marks
                .iter()
                .find(|m| m["type"] == "link")
                .and_then(|m| m["attrs"]["href"].as_str())
                && s != href
            {
                s = format!("[{s}]({href})");
            }
            format!("{pre}{s}{post}")
        }
        "hardBreak" => "\n".into(),
        "mention" => attr("text"),
        "emoji" => match attr("text") {
            t if t.is_empty() => attr("shortName"),
            t => t,
        },
        "inlineCard" | "blockCard" => attr("url"),
        "status" => attr("text"),
        "date" => attr("timestamp")
            .parse::<i64>()
            .ok()
            .and_then(chrono::DateTime::from_timestamp_millis)
            .map(|d| d.format("%Y-%m-%d").to_string())
            .unwrap_or_default(),
        _ => spans(n),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_what_docs_use() {
        for md in [
            "Plain words.\n\nSecond paragraph.",
            "**Status:** in review as [admin#2063](https://github.com/o/admin/pull/2063), then `sql`.",
            "- one\n- two\n  - nested\n- three",
            "1. first\n2. second",
            "## Heading\n\n> quoted\n\n```sql\nselect 1\n```",
            "| a | b |\n| --- | --- |\n| 1 | 2 |",
            "*soft* and ~~gone~~",
        ] {
            assert_eq!(to_markdown(&from_markdown(md)), md);
        }
    }

    #[test]
    fn wrapped_lines_join_and_relative_links_lose_only_the_link() {
        assert_eq!(
            to_markdown(&from_markdown("one\ntwo [x](../docs/x.md)")),
            "one two x"
        );
    }

    #[test]
    fn a_message_keeps_its_lines() {
        assert_eq!(
            to_markdown(&from_message("one\ntwo\n\nthree")),
            "one\ntwo\n\nthree"
        );
    }

    #[test]
    fn code_in_bold_keeps_only_marks_jira_accepts() {
        let doc = from_markdown("**`x`**");
        assert_eq!(
            doc["content"][0]["content"][0]["marks"],
            json!([{"type": "code"}])
        );
    }

    #[test]
    fn unknown_nodes_keep_their_words() {
        let doc = json!({"type": "doc", "content": [
            {"type": "panel", "content": [{"type": "paragraph", "content": [
                {"type": "text", "text": "ask "}, {"type": "mention", "attrs": {"text": "@Ana"}}]}]},
            {"type": "mediaSingle", "content": [{"type": "media"}]}]});
        assert_eq!(to_markdown(&doc), "ask @Ana\n\n*(attachment)*");
    }
}
