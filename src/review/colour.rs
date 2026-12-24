//! A file's text in colour. All of it is read, so that a string or a comment over many lines is
//! right inside a hunk too.

use std::str::FromStr;
use std::sync::OnceLock;

use brd_model::review::{Text, Token};
use syntect::highlighting::{
    Color, HighlightIterator, HighlightState, Highlighter, ScopeSelectors, Theme, ThemeItem,
};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};

/// Past these a file stays plain: it is data, and would take seconds.
const MAX_BYTES: usize = 2_000_000;
const MAX_LINE: usize = 2_000;

/// Which scopes get which token. A longer selector wins over a shorter one.
const SCOPES: &[(Token, &str)] = &[
    (Token::Comment, "comment, punctuation.definition.comment"),
    (
        Token::String,
        "string, constant.character, punctuation.definition.string, constant.other.symbol, markup.raw",
    ),
    (
        Token::Plain,
        "string source, string meta.template.expression, string meta.interpolation",
    ),
    (
        Token::Number,
        "constant.numeric, constant.language, constant.other",
    ),
    (
        Token::Keyword,
        "keyword, storage, punctuation.definition.keyword, variable.language",
    ),
    (Token::Plain, "keyword.operator"),
    (
        Token::Keyword,
        "keyword.operator.word, keyword.operator.new, keyword.operator.expression, keyword.operator.logical.python",
    ),
    (
        Token::Type,
        "entity.name.type, entity.name.class, entity.name.struct, entity.name.enum, entity.name.trait, entity.name.interface, entity.name.namespace, entity.other.inherited-class, support.type, support.class",
    ),
    (
        Token::Function,
        "entity.name.function, support.function, variable.function, meta.function-call entity.name.function",
    ),
    (
        Token::Variable,
        "variable.parameter, support.type.property-name, meta.mapping.key string",
    ),
    (
        Token::Tag,
        "entity.name.tag, markup.heading, entity.name.section",
    ),
    (
        Token::Attribute,
        "entity.other.attribute-name, variable.annotation, meta.annotation",
    ),
];

struct Colours {
    syntaxes: SyntaxSet,
    theme: Theme,
}

/// A theme whose colours are the numbers of tokens.
fn colours() -> &'static Colours {
    static ONCE: OnceLock<Colours> = OnceLock::new();
    ONCE.get_or_init(|| {
        let number = |t: Token| {
            let r = Token::ALL.iter().position(|a| *a == t).unwrap_or(0) as u8;
            Color {
                r,
                g: 0,
                b: 0,
                a: 255,
            }
        };
        let mut theme = Theme::default();
        theme.settings.foreground = Some(number(Token::Plain));
        for (t, scopes) in SCOPES {
            let mut item = ThemeItem {
                scope: ScopeSelectors::from_str(scopes).expect("a selector"),
                ..Default::default()
            };
            item.style.foreground = Some(number(*t));
            theme.scopes.push(item);
        }
        Colours {
            syntaxes: two_face::syntax::extra_newlines(),
            theme,
        }
    })
}

fn syntax<'a>(all: &'a SyntaxSet, path: &str, first: &str) -> Option<&'a SyntaxReference> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    // Those that go by another's rules.
    let ext = match ext {
        "mts" | "cts" => "ts",
        "mjs" | "cjs" | "jsx" => "js",
        "jsonl" | "jsonc" | "webmanifest" => "json",
        "mdx" => "md",
        e => e,
    };
    (all.find_syntax_by_extension(name))
        .or_else(|| {
            all.find_syntax_by_extension(ext)
                .filter(|_| !ext.is_empty())
        })
        .or_else(|| {
            let name = name.to_ascii_lowercase();
            (name.starts_with("dockerfile")).then(|| all.find_syntax_by_name("Dockerfile"))?
        })
        .or_else(|| all.find_syntax_by_first_line(first))
        .filter(|s| s.name != "Plain Text")
}

pub fn text(bytes: &[u8], path: &str) -> Text {
    if bytes.contains(&0) {
        return vec![];
    }
    let text = String::from_utf8_lossy(bytes);
    let plain = |l: &str| vec![(0, l.to_string())];
    let lines = || text.strip_suffix('\n').unwrap_or(&text).split('\n');
    if text.is_empty() {
        return vec![];
    }
    let Colours { syntaxes, theme } = colours();
    let first = text.lines().next().unwrap_or_default();
    let Some(syntax) = syntax(syntaxes, path, first).filter(|_| bytes.len() <= MAX_BYTES) else {
        return lines().map(plain).collect();
    };
    let highlighter = Highlighter::new(theme);
    let mut parse = ParseState::new(syntax);
    let mut state = HighlightState::new(&highlighter, ScopeStack::new());
    lines()
        .map(|l| {
            if l.len() > MAX_LINE {
                return plain(l);
            }
            let line = format!("{l}\n");
            let Ok(ops) = parse.parse_line(&line, syntaxes) else {
                return plain(l);
            };
            let mut out: Vec<(u8, String)> = vec![];
            for (style, s) in HighlightIterator::new(&mut state, &ops, &line, &highlighter) {
                let s = s.strip_suffix('\n').unwrap_or(s);
                // Space has no colour, so it goes with what is before it.
                match out.last_mut() {
                    _ if s.is_empty() => {}
                    Some((t, text)) if *t == style.foreground.r || s.trim().is_empty() => {
                        text.push_str(s);
                    }
                    _ => out.push((style.foreground.r, s.into())),
                }
            }
            out
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(text: &Text, line: usize, word: &str) -> Token {
        let found = text[line].iter().find(|(_, s)| s.contains(word));
        Token::of(found.expect(word).0)
    }

    #[test]
    fn tsx_is_coloured_and_keeps_its_text() {
        let code = "/* one\ntwo */\nconst a: Foo = `x${b}`;\nreturn <Row id={1} />;\r\n";
        let t = text(code.as_bytes(), "src/a.tsx");
        let joined: Vec<String> = (t.iter())
            .map(|l| l.iter().map(|(_, s)| s.as_str()).collect())
            .collect();
        assert_eq!(joined.join("\n") + "\n", code);
        assert_eq!(token(&t, 1, "two"), Token::Comment);
        assert_eq!(token(&t, 2, "const"), Token::Keyword);
        assert_eq!(token(&t, 2, "Foo"), Token::Type);
        assert_eq!(token(&t, 2, "x"), Token::String);
        assert_eq!(token(&t, 3, "1"), Token::Number);
    }

    #[test]
    fn what_has_no_syntax_is_plain() {
        assert_eq!(text(b"a\n\nb", "x.nope")[2], [(0, "b".to_string())]);
        assert!(text(b"\0\x01", "x.png").is_empty() && text(b"", "a.rs").is_empty());
    }
}
