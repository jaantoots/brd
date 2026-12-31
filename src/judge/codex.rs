//! Codex as the reviewer.

use std::process::Command;

use brd_model::{Reviewer, Tokens};
use serde_json::Value;

use super::{Seen, prompt};

/// Dollars for a million tokens: input, cached input, output. From
/// <https://developers.openai.com/api/docs/pricing>, for requests of up to 272k tokens, which is all
/// that Codex gives the model.
const PRICES: [f64; 3] = [8.0, 0.4, 40.0];

pub fn command() -> Command {
    let mut c = Command::new("codex");
    c.args(["exec", "--ignore-user-config", "--ignore-rules"])
        .args(["--no-read-memories", "--web-search", "disabled"])
        .args(["--no-subagents", "--disable", "apps"])
        .args(["--disable", "plugins"])
        .args(["-s", "read-only", "--skip-git-repo-check", "--ephemeral"])
        .args(["-m", Reviewer::Codex.model(), "--effort", "high", "--json"])
        .args(["--", &prompt("view_image")]);
    c
}

/// Take in an event. Gives what the reviewer says in it, short of its report.
pub fn note(seen: &mut Seen, e: &Value) -> Option<String> {
    let item = &e["item"];
    match (e["type"].as_str()?, item["type"].as_str()) {
        ("item.completed", Some("command_execution")) => seen.steps += 1,
        ("item.completed", Some("tool_call")) if item["tool"] == "view_image" => seen.steps += 1,
        ("item.completed", Some("agent_message")) => {
            let text = item["text"].as_str()?.trim();
            if item["phase"] == "commentary" {
                seen.doing = text.into();
                return Some(text.into());
            }
            seen.last = text.into();
        }
        ("turn.completed", _) => {
            let n = |name: &str| e["usage"][name].as_u64();
            let t = Tokens {
                input: n("input_tokens")?,
                cached: n("cached_input_tokens").unwrap_or(0),
                output: n("output_tokens")?,
            };
            seen.tokens = Some(t);
            seen.cost = Some(cost(t));
        }
        _ => {}
    }
    None
}

fn cost(t: Tokens) -> f64 {
    let [input, cached, output] = PRICES;
    let new = t.input.saturating_sub(t.cached);
    (new as f64 * input + t.cached as f64 * cached + t.output as f64 * output) / 1e6
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_run_is_followed_by_its_events() {
        let mut s = Seen::default();
        let item = |i: Value| json!({"type": "item.completed", "item": i});
        let says = |phase: &str, text: &str| {
            item(json!({"type": "agent_message", "phase": phase, "text": text}))
        };
        let said = note(&mut s, &says("commentary", "Looking."));
        assert_eq!(said.as_deref(), Some("Looking."));
        // A command is also a call of the tool that runs it.
        note(&mut s, &item(json!({"type": "tool_call", "tool": "exec"})));
        note(&mut s, &item(json!({"type": "command_execution"})));
        note(
            &mut s,
            &item(json!({"type": "tool_call", "tool": "view_image"})),
        );
        assert_eq!(note(&mut s, &says("final_answer", "x")), None);
        note(
            &mut s,
            &json!({"type": "turn.completed", "usage": {
            "input_tokens": 627_858, "cached_input_tokens": 564_263, "output_tokens": 1_909}}),
        );
        let all = (s.steps, s.doing.as_str(), s.last.as_str());
        assert_eq!(all, (2, "Looking.", "x"));
        assert_eq!(format!("{:.2}", s.cost.unwrap()), "0.81");
    }
}
