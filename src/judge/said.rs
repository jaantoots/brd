//! What you said to a session, from the logs that Claude Code and Codex keep. Their formats aren't
//! promised to anyone, so what isn't recognised is left out.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::events::CODEX;

/// A message of yours, after the questions it may answer.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Message {
    pub at: String,
    pub asked: String,
    pub text: String,
}

/// All of a session's, oldest first and each once: a resumed one is logged again.
pub fn to(home: &Path, session: &str) -> Vec<Message> {
    let (name, roots) = match session.strip_prefix(CODEX) {
        Some(id) => (id, vec![".codex/sessions", ".codex/archived_sessions"]),
        None => (session, vec![".claude/projects"]),
    };
    let mut logs = vec![];
    for root in roots {
        find(&home.join(root), &format!("{name}.jsonl"), &mut logs);
    }
    let texts = logs.iter().filter_map(|p| std::fs::read(p).ok());
    let all: BTreeSet<Message> = texts
        .flat_map(|t| conversation(&String::from_utf8_lossy(&t)))
        .collect();
    all.into_iter().collect()
}

fn find(dir: &Path, ending: &str, into: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            find(&e.path(), ending, into);
        } else if e.file_name().to_string_lossy().ends_with(ending) {
            into.push(e.path());
        }
    }
}

fn conversation(log: &str) -> Vec<Message> {
    let mut out = vec![];
    let mut asked = String::new();
    for e in log.lines().filter_map(|l| serde_json::from_str(l).ok()) {
        let e: Value = e;
        if e["type"] == "session_meta" && !e["payload"]["source"]["subagent"].is_null() {
            return vec![];
        }
        let item = &e["payload"]["item"];
        let (yours, content) = if item["type"] == "UserMessage" {
            (true, &item["content"])
        } else if item["type"] == "AgentMessage" {
            (false, &item["content"])
        } else if e["type"] == "assistant" {
            (false, &e["message"]["content"])
        } else if e["origin"]["kind"] == "human" {
            (true, &e["message"]["content"])
        } else if e["attachment"]["origin"]["kind"] == "human" {
            // Typed while it was at work.
            (true, &e["attachment"]["prompt"])
        } else {
            continue;
        };
        let text = without(
            &words(content),
            &["system-reminder", "artifact-view-context"],
        );
        if text.is_empty() {
            continue;
        }
        if yours {
            out.push(Message {
                at: e["timestamp"].as_str().unwrap_or_default().into(),
                asked: std::mem::take(&mut asked),
                text,
            });
        } else {
            let questions: Vec<&str> = text.lines().filter(|l| l.contains('?')).collect();
            asked = questions.join("\n");
        }
    }
    out
}

fn words(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => {
            let texts: Vec<&str> = parts.iter().filter_map(|p| p["text"].as_str()).collect();
            texts.join("\n")
        }
        _ => String::new(),
    }
}

/// Take out what the agent's program put in between these tags.
fn without(text: &str, tags: &[&str]) -> String {
    let mut text = text.to_string();
    for tag in tags {
        let end = format!("</{tag}>");
        while let Some(from) = text.find(&format!("<{tag}"))
            && let Some(len) = text[from..].find(&end)
        {
            text.replace_range(from..from + len + end.len(), "");
        }
    }
    text.trim().into()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn log(entries: &[Value]) -> String {
        entries.iter().map(|e| format!("{e}\n")).collect()
    }

    #[test]
    fn questions_stay_with_their_answers() {
        let all = conversation(&log(&[
            json!({"type": "assistant", "message": {"content": [
                {"type": "text", "text": "My review.\nBlock deletion?\nStart building?"}]}}),
            json!({"timestamp": "1", "origin": {"kind": "human"},
                "message": {"content": "<system-reminder a>x</system-reminder>No. Go ahead."}}),
            json!({"type": "user", "message": {"content": "a tool's result"}}),
            json!({"timestamp": "2", "attachment": {"origin": {"kind": "human"}, "prompt": "Actually wait."}}),
        ]));
        let of = |at: &str, asked: &str, text: &str| Message {
            at: at.into(),
            asked: asked.into(),
            text: text.into(),
        };
        assert_eq!(
            all,
            [
                of("1", "Block deletion?\nStart building?", "No. Go ahead."),
                of("2", "", "Actually wait.")
            ]
        );
    }

    #[test]
    fn a_codex_session_is_found_when_archived_and_a_subagent_is_not_you() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".codex/archived_sessions");
        std::fs::create_dir_all(&dir).unwrap();
        let said = log(&[
            json!({"type": "response_item", "payload": {"role": "user", "content": [{"text": "setup"}]}}),
            json!({"payload": {"item": {"type": "AgentMessage", "content": [{"text": "Which one?"}]}}}),
            json!({"timestamp": "1", "payload": {"item": {"type": "UserMessage", "content": [{"text": "Blue"}]}}}),
        ]);
        let path = dir.join("rollout-example.jsonl");
        std::fs::write(&path, format!("not JSON\n{said}")).unwrap();
        let all = to(home.path(), "codex:example");
        assert_eq!((all.len(), all[0].asked.as_str()), (1, "Which one?"));
        let sub = json!({"type": "session_meta", "payload": {"source": {"subagent": "review"}}});
        std::fs::write(&path, format!("{sub}\n{said}")).unwrap();
        assert!(to(home.path(), "codex:example").is_empty());
    }
}
