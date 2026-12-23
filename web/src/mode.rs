//! What the command line is asking, and the answers it offers.

use brd_model::*;

use crate::icons::{self, Icon};
use crate::keys::{Act, KEYS};
use crate::time;

/// A new item so far.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Draft {
    pub title: String,
    pub brief: Option<String>,
    pub links: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Mode {
    Filter,
    Command,
    Board,
    Status(i64),
    Priority(i64),
    Assign(i64),
    Comment(i64),
    Reply(i64),
    HoldOn(i64),
    HoldUntil(i64, String),
    Outcome(i64),
    /// Where the work went, for the outcomes that must say.
    Went(i64, Outcome),
    NewTitle,
    NewMore(Draft),
}

impl Mode {
    /// Letters are typed rather than chosen.
    pub fn typed(&self) -> bool {
        !matches!(
            self,
            Self::Board | Self::Status(_) | Self::Priority(_) | Self::Outcome(_)
        )
    }

    /// The item it is about; the prompt stays on it wherever the cursor goes.
    pub fn item(&self) -> Option<i64> {
        match self {
            Self::Status(id)
            | Self::Priority(id)
            | Self::Assign(id)
            | Self::Comment(id)
            | Self::Reply(id)
            | Self::HoldOn(id)
            | Self::HoldUntil(id, _)
            | Self::Outcome(id)
            | Self::Went(id, _) => Some(*id),
            _ => None,
        }
    }

    /// Text worth keeping when Esc leaves the prompt.
    pub fn draft(&self) -> Option<String> {
        match self {
            Self::Comment(id) => Some(format!("comment {id}")),
            Self::Reply(id) => Some(format!("reply {id}")),
            Self::NewTitle => Some("new".into()),
            _ => None,
        }
    }

    pub fn icon(&self) -> Icon {
        match self {
            Self::Filter => icons::FIND,
            Self::Command => icons::WORKING,
            Self::Board => icons::BOARD,
            Self::Status(_) => icons::PROGRESS,
            Self::Priority(_) => icons::HIGH,
            Self::Assign(_) => icons::PERSON,
            Self::Comment(_) => icons::THREAD,
            Self::Reply(_) => icons::ANSWER,
            Self::HoldOn(_) | Self::HoldUntil(..) => icons::WAIT,
            Self::Outcome(_) | Self::Went(..) => icons::CLOSE_OUT,
            Self::NewTitle | Self::NewMore(_) => icons::PLUS,
        }
    }

    /// What is asked, in the empty prompt.
    pub fn asks(&self) -> String {
        match self {
            Self::Filter => "words, turn:you, is:merge, who:name, repo:name".into(),
            Self::Command => "command".into(),
            Self::Board => "board".into(),
            Self::Status(_) => "status".into(),
            Self::Priority(_) => "priority".into(),
            Self::Assign(_) => "assign to".into(),
            Self::Comment(_) => "comment, as markdown; shift ⏎ for a new line".into(),
            Self::Reply(_) => "answer".into(),
            Self::HoldOn(_) => "waiting on whom, or what".into(),
            Self::HoldUntil(_, who) => format!("{who}, until: 12-28, mon, +3 or nothing"),
            Self::Outcome(_) => "closed as".into(),
            Self::Went(_, Outcome::HandedOff) => "to whom".into(),
            Self::Went(..) => "ticket key or URL".into(),
            Self::NewTitle => "title".into(),
            Self::NewMore(_) => "a link, or what happens in a line or two; ⏎ to add it".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pick {
    Status(Phase),
    Priority(Priority),
    Assignee(Option<Person>),
    Outcome(Outcome),
    Reopen,
    /// Who or what, from those already waited on.
    Who(String),
    Until(Option<String>),
    Resume,
    Board(String),
    Run(Act),
}

/// One answer: its key, its sign, its words.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub key: String,
    pub icon: Option<Icon>,
    pub text: String,
    pub note: String,
    /// What it is now.
    pub now: bool,
    /// Applies to the row under the cursor.
    pub on: bool,
    pub pick: Pick,
}

impl Choice {
    fn new(
        key: impl Into<String>,
        icon: Option<Icon>,
        text: impl Into<String>,
        pick: Pick,
    ) -> Self {
        Self {
            key: key.into(),
            icon,
            text: text.into(),
            note: String::new(),
            now: false,
            on: true,
            pick,
        }
    }
    fn now(self, now: bool) -> Self {
        Self { now, ..self }
    }
}

/// What the choices are drawn from.
pub struct Known<'a> {
    pub row: Option<&'a Row>,
    pub people: &'a [Person],
    pub found: &'a [Person],
    pub rows: &'a [std::sync::Arc<Row>],
    pub boards: &'a [BoardSummary],
    pub slug: &'a str,
    pub text: &'a str,
    pub now: f64,
}

pub fn choices(m: &Mode, k: &Known) -> Vec<Choice> {
    let typed = k.text.trim().to_lowercase();
    match m {
        Mode::Status(_) => ["t", "p", "r", "d", "w"]
            .into_iter()
            .zip([
                Phase::Todo,
                Phase::Progress,
                Phase::Review,
                Phase::Done,
                Phase::Wont,
            ])
            .map(|(key, p)| {
                Choice::new(key, Some(icons::phase(p)), p.name(), Pick::Status(p))
                    .now(k.row.and_then(|r| r.phase) == Some(p))
            })
            .collect(),
        Mode::Priority(_) => (Priority::ALL.into_iter().enumerate())
            .map(|(i, p)| {
                let key = (i + 1).to_string();
                Choice::new(key, Some(icons::priority(p)), p.name(), Pick::Priority(p))
                    .now(k.row.and_then(|r| r.priority) == Some(p))
            })
            .collect(),
        Mode::Outcome(_) => {
            let mut out: Vec<Choice> = (["f", "r", "a", "h", "n", "w"].into_iter())
                .zip(Outcome::ALL)
                .map(|(key, o)| {
                    Choice::new(key, Some(icons::outcome(o)), o.name(), Pick::Outcome(o))
                        .now(k.row.and_then(|r| r.closed.as_ref()).map(|c| c.outcome) == Some(o))
                })
                .collect();
            if k.row.is_some_and(|r| r.closed.is_some()) {
                out.push(Choice::new("o", Some(icons::UNDO), "Reopen", Pick::Reopen));
            }
            out
        }
        Mode::Board => (k.boards.iter().enumerate())
            .map(|(i, b)| {
                let key = if i < 9 {
                    (i + 1).to_string()
                } else {
                    String::new()
                };
                let pick = Pick::Board(b.board.slug.clone());
                Choice {
                    note: if b.you > 0 {
                        b.you.to_string()
                    } else {
                        String::new()
                    },
                    ..Choice::new(key, None, &b.board.name, pick).now(b.board.slug == k.slug)
                }
            })
            .collect(),
        Mode::Assign(_) => {
            let now = k.row.and_then(|r| r.assignee.as_ref());
            let mut people: Vec<&Person> = (k.people.iter().chain(k.found))
                .filter(|p| p.name.to_lowercase().contains(&typed))
                .collect();
            let mut seen = std::collections::HashSet::new();
            people.retain(|p| seen.insert(&p.id));
            let mut out: Vec<Choice> = (people.into_iter().enumerate())
                .map(|(i, p)| {
                    // No name has a digit in it, so digits can choose while letters search.
                    let key = if i < 9 {
                        (i + 1).to_string()
                    } else {
                        String::new()
                    };
                    let pick = Pick::Assignee(Some(p.clone()));
                    Choice::new(key, Some(icons::PERSON), &p.name, pick)
                        .now(now.is_some_and(|n| n.id == p.id))
                })
                .collect();
            if "unassigned".contains(&typed) {
                out.push(
                    Choice::new(
                        "0",
                        Some(icons::NOTHING),
                        "Unassigned",
                        Pick::Assignee(None),
                    )
                    .now(now.is_none()),
                );
            }
            out
        }
        Mode::HoldOn(_) => {
            // What is typed comes first, then those it could be short for.
            let raw = k.text.trim().to_string();
            let mut who: Vec<String> = Some(raw).into_iter().filter(|t| !t.is_empty()).collect();
            let waited = (k.rows.iter())
                .filter_map(|r| r.waiting.as_ref()?.on.clone())
                .chain(k.people.iter().skip(1).map(|p| p.name.clone()));
            for w in waited.filter(|w| w.to_lowercase().contains(&typed)) {
                if !who.contains(&w) && who.len() < 8 {
                    who.push(w);
                }
            }
            let mut out: Vec<Choice> = (who.into_iter())
                .map(|w| Choice::new("", Some(icons::PERSON), &w, Pick::Who(w.clone())))
                .collect();
            if k.row.is_some_and(|r| r.waiting.is_some()) {
                out.push(Choice::new(
                    "",
                    Some(icons::START),
                    "Stop waiting",
                    Pick::Resume,
                ));
            }
            out
        }
        Mode::HoldUntil(..) => {
            let named = [
                ("No date", ""),
                ("Tomorrow", "tomorrow"),
                ("Monday", "mon"),
                ("In a week", "+7"),
            ];
            let date = time::until(k.now, k.text);
            let exact = date.map(|d| (d.clone(), Some(d)));
            let named = (named.into_iter())
                .filter(|(w, _)| w.to_lowercase().contains(&typed))
                .map(|(w, date)| (w.to_string(), time::until(k.now, date)));
            (exact.into_iter().chain(named))
                .map(|(words, date)| Choice {
                    note: date.clone().filter(|d| *d != words).unwrap_or_default(),
                    ..Choice::new("", Some(icons::CLOCK), words, Pick::Until(date))
                })
                .collect()
        }
        Mode::Command => {
            let mut out: Vec<(usize, Choice)> = KEYS
                .iter()
                .filter(|key| !matches!(key.act, Act::Choose | Act::Go | Act::Command))
                .filter_map(|key| {
                    let rank = if key.name.starts_with(&typed) {
                        0
                    } else if key.name.contains(&typed) {
                        1
                    } else if key.words.to_lowercase().contains(&typed) {
                        2
                    } else {
                        return None;
                    };
                    let shown = crate::keys::shown(key.keys[0]);
                    let choice = Choice {
                        note: key.words.into(),
                        ..Choice::new(shown, None, key.name, Pick::Run(key.act))
                    };
                    Some((rank, choice))
                })
                .collect();
            out.sort_by_key(|(rank, _)| *rank);
            out.into_iter().map(|(_, c)| c).collect()
        }
        _ => vec![],
    }
}

/// A ticket key or link, as a link.
pub fn went(text: &str, site: Option<&str>) -> Option<String> {
    let t = text.trim();
    let key = t.to_uppercase();
    match site {
        Some(site) if is_ticket_key(&key) => Some(format!("https://{site}/browse/{key}")),
        _ => http(t).map(str::to_string),
    }
}

/// The text when it is a web address and nothing else.
pub fn http(t: &str) -> Option<&str> {
    let ok = url::Url::parse(t).is_ok_and(|u| matches!(u.scheme(), "http" | "https"));
    (ok && !t.contains(char::is_whitespace)).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moves::tests::row;

    fn known<'a>(row: Option<&'a Row>, people: &'a [Person], text: &'a str) -> Known<'a> {
        Known {
            row,
            people,
            found: people,
            rows: &[],
            boards: &[],
            slug: "",
            text,
            now: time::parse("2026-12-23").unwrap(),
        }
    }

    #[test]
    fn choices_have_their_own_keys() {
        let mut r = row(1);
        r.closed = Some(Closed {
            outcome: Outcome::Fixed,
            to: None,
            at: None,
        });
        for m in [Mode::Status(1), Mode::Priority(1), Mode::Outcome(1)] {
            let all = choices(&m, &known(Some(&r), &[], ""));
            let keys: std::collections::HashSet<_> = all.iter().map(|c| &c.key).collect();
            assert_eq!(keys.len(), all.len(), "{m:?}");
        }
    }

    #[test]
    fn people_are_listed_once_and_searched_by_name() {
        let p = |id: &str, name: &str| Person {
            id: id.into(),
            name: name.into(),
        };
        let people = [p("1", "Ada Byron"), p("2", "Bo Ek")];
        let names = |text| -> Vec<String> {
            (choices(&Mode::Assign(1), &known(None, &people, text)).into_iter())
                .map(|c| c.text)
                .collect()
        };
        assert_eq!(names(""), ["Ada Byron", "Bo Ek", "Unassigned"]);
        assert_eq!(names("ek"), ["Bo Ek"]);
        assert_eq!(names("una"), ["Unassigned"]);
    }

    #[test]
    fn what_is_typed_is_the_first_answer() {
        let people = [("1", "Me"), ("2", "Annika Tamm")].map(|(id, name)| Person {
            id: id.into(),
            name: name.into(),
        });
        let first = |m: &Mode, text| choices(m, &known(None, &people, text)).remove(0).pick;
        assert_eq!(first(&Mode::HoldOn(1), "Ann"), Pick::Who("Ann".into()));
        assert_eq!(first(&Mode::HoldOn(1), ""), Pick::Who("Annika Tamm".into()));
        let until = Mode::HoldUntil(1, "Ann".into());
        assert_eq!(first(&until, ""), Pick::Until(None));
        assert_eq!(first(&until, "+2"), Pick::Until(Some("2026-12-25".into())));
        assert!(choices(&until, &known(None, &[], "someday")).is_empty());
    }

    #[test]
    fn commands_match_names_before_words() {
        let all = choices(&Mode::Command, &known(None, &[], "st"));
        assert_eq!(all[0].text, "status");
    }

    #[test]
    fn where_work_went() {
        let site = Some("x.atlassian.net");
        assert_eq!(
            went(" pa-12 ", site).as_deref(),
            Some("https://x.atlassian.net/browse/PA-12")
        );
        assert_eq!(went("PA-12", None), None);
        assert_eq!(
            went("https://a.b/c", None).as_deref(),
            Some("https://a.b/c")
        );
        assert_eq!(went("javascript:alert(1)", site), None);
        assert_eq!(http("see https://a.b"), None);
    }
}
