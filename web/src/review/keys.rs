//! The keys of the review page. Most act on code, so they are other than those of the list; undo, browse
//! and edit are the same.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Do {
    Next,
    Prev,
    NextFile,
    PrevFile,
    NextLeft,
    PrevLeft,
    Toggle,
    ToggleFile,
    ToggleAll,
    Undo,
    Hide,
    Fold,
    Up,
    Down,
    Filter,
    Editor,
    Browse,
    Failed,
    AnyPr,
    CopyRef,
    CopyLink,
    CopyCode,
    About,
    NextThread,
    PrevThread,
    Answer,
    Resolve,
    Comment,
    CommentPr,
    Verdict,
    Refresh,
    Keys,
    Back,
}

impl Do {
    /// Goes on while the key is held.
    pub fn repeats(self) -> bool {
        matches!(
            self,
            Self::Next | Self::Prev | Self::NextFile | Self::PrevFile
        )
    }
}

pub struct Key {
    pub keys: &'static [&'static str],
    pub act: Do,
    pub name: &'static str,
    pub words: &'static str,
}

macro_rules! keys {
    ($([$($k:literal)+] $act:ident $name:literal $words:literal;)*) => {
        &[$(Key { keys: &[$($k),+], act: Do::$act, name: $name, words: $words }),*]
    };
}

pub const KEYS: &[Key] = keys! {
    ["j" "ArrowDown"] Next "down" "next hunk";
    ["k" "ArrowUp"] Prev "up" "previous hunk";
    ["J"] NextFile "file ↓" "next file, also a reviewed one";
    ["K"] PrevFile "file ↑" "previous file, also a reviewed one";
    ["n"] NextLeft "next left" "next hunk with lines to review";
    ["N"] PrevLeft "prev left" "previous hunk with lines to review";
    ["r"] Toggle "reviewed" "mark the chosen lines or the hunk as reviewed, or no longer";
    ["R"] ToggleFile "file" "mark the file as reviewed, or no longer";
    ["A"] ToggleAll "all" "mark all files the filter leaves as reviewed, or no longer";
    ["u" "z"] Undo "undo" "take the last mark back";
    ["h"] Hide "hide" "hide what is reviewed, or show it";
    ["e"] Fold "fold" "fold the file, or unfold it";
    ["]"] Up "next PR" "next PR of the item";
    ["["] Down "prev PR" "previous PR of the item";
    ["/"] Filter "files" "filter files: words, *.ts, is:todo, !test";
    ["E"] Editor "editor" "open the line in your editor";
    ["o"] Browse "browse" "open the PR on GitHub";
    ["f"] Failed "failed" "open the check that failed, or choose which";
    ["O"] AnyPr "any PR" "review any PR, by its URL or repo#n";
    ["y"] CopyRef "copy" "copy the path and lines";
    ["Y"] CopyLink "copy url" "copy a link to the lines";
    ["c"] CopyCode "code" "copy the lines";
    ["i"] About "about" "show the description and the conversation, or put them away";
    ["t"] NextThread "thread ↓" "next open thread";
    ["T"] PrevThread "thread ↑" "previous open thread";
    ["a"] Answer "answer" "answer the thread";
    ["x"] Resolve "resolve" "resolve the thread, or open it again; shown first";
    ["m"] Comment "comment" "comment on the chosen lines";
    ["M"] CommentPr "comment PR" "comment on the PR";
    ["v"] Verdict "verdict" "submit your review: comment, approve or request changes";
    ["g"] Refresh "refresh" "read the PR again";
    ["?"] Keys "keys" "this map";
    ["Escape" "q"] Back "back" "back out one step";
};

pub fn find(key: &str) -> Option<&'static Key> {
    KEYS.iter().find(|k| k.keys.contains(&key))
}

pub fn of(act: Do) -> &'static Key {
    (KEYS.iter().find(|k| k.act == act)).expect("every act has a key")
}

pub fn tip(act: Do) -> String {
    let k = of(act);
    format!("{} ({})", k.words, crate::keys::shown(k.keys[0]))
}

/// The keyboard, as in `crate::keys::BOARD`.
pub const BOARD: [&[(&str, &str)]; 4] = [
    &[("Escape", ""), ("", ""), ("", "")],
    &[
        ("", ""),
        ("q", ""),
        ("", ""),
        ("e", "E"),
        ("r", "R"),
        ("t", "T"),
        ("y", "Y"),
        ("u", ""),
        ("i", ""),
        ("o", "O"),
        ("", ""),
        ("[", ""),
        ("]", ""),
    ],
    &[
        ("", ""),
        ("a", "A"),
        ("", ""),
        ("", ""),
        ("f", ""),
        ("g", ""),
        ("h", ""),
        ("j", "J"),
        ("k", "K"),
        ("", ""),
        ("", ""),
    ],
    &[
        ("", ""),
        ("z", ""),
        ("x", ""),
        ("c", ""),
        ("v", ""),
        ("", ""),
        ("n", "N"),
        ("m", "M"),
        ("", ""),
        ("", ""),
        ("/", "?"),
    ],
];

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn no_key_does_two_things_and_all_are_on_the_map() {
        let mut seen = HashSet::new();
        let caps: HashSet<&str> = (BOARD.iter().copied().flatten())
            .flat_map(|(a, b)| [*a, *b])
            .collect();
        for k in KEYS {
            assert!(k.keys.iter().all(|k| seen.insert(*k)), "{}", k.name);
            assert!(k.keys.iter().any(|k| caps.contains(k)), "{}", k.name);
        }
        assert!(caps.iter().all(|c| c.is_empty() || find(c).is_some()));
    }

    #[test]
    fn what_the_list_has_too_is_on_the_same_key() {
        use crate::keys::{self, Act};
        for (here, there) in [
            (Do::Undo, Act::Undo),
            (Do::Browse, Act::Browse),
            (Do::Editor, Act::Edit),
        ] {
            assert_eq!(of(here).keys, keys::of(there).keys);
        }
    }
}
