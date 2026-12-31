//! Claude as the reviewer, by Claude Code.

use std::path::Path;
use std::process::Command;

use brd_model::{Reviewer, Tokens};
use serde_json::{Value, json};

use super::{Seen, prompt};

pub fn command(dir: &Path) -> Result<Command, String> {
    // The sandbox goes by real paths, and a temporary directory is often behind a link.
    let dir = dir.canonicalize();
    let dir = dir.map_err(|e| format!("cannot find the packet: {e}"))?;
    let settings = json!({"sandbox": {
        "enabled": true,
        "failIfUnavailable": true,
        "allowUnsandboxedCommands": false,
        "autoAllowBashIfSandboxed": true,
        "network": {"allowedDomains": []},
        "filesystem": {"denyWrite": [dir]},
    }});
    let mut c = Command::new("claude");
    c.args(["-p", "--safe-mode", "--disable-slash-commands"])
        .args(["--strict-mcp-config", "--setting-sources", ""])
        .args(["--settings", &settings.to_string()])
        .args(["--tools", "Bash,Read", "--permission-mode", "dontAsk"])
        .args(["--no-session-persistence", "--effort", "high"])
        .args(["--model", Reviewer::Claude.model()])
        .args(["--output-format", "stream-json", "--verbose"])
        .args(["--", &prompt("Read")])
        // Your shell's aliases and setup would be in every command.
        .env("SHELL", "/bin/bash")
        .env_remove("CLAUDE_ENV_FILE");
    Ok(c)
}

/// Take in an event. Gives what the reviewer says in it, short of its report: only what comes before
/// another step is known not to be that.
pub fn note(seen: &mut Seen, e: &Value) -> Option<String> {
    match e["type"].as_str()? {
        "assistant" => {
            let mut said = None;
            for part in e["message"]["content"].as_array()? {
                if part["type"] == "text" {
                    // A report can come in parts.
                    let text = format!("{}\n\n{}", seen.last, part["text"].as_str()?);
                    seen.last = text.trim().into();
                } else if part["type"] == "tool_use" {
                    seen.steps += 1;
                    if !seen.last.is_empty() {
                        seen.doing = std::mem::take(&mut seen.last);
                        said = Some(seen.doing.clone());
                    }
                }
            }
            return said;
        }
        "result" => {
            let n = |name: &str| e["usage"][name].as_u64().unwrap_or(0);
            let cached = n("cache_read_input_tokens");
            seen.tokens = Some(Tokens {
                input: n("input_tokens") + n("cache_creation_input_tokens") + cached,
                cached,
                output: n("output_tokens"),
            });
            seen.cost = e["total_cost_usd"].as_f64();
        }
        _ => {}
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_is_followed_by_its_events() {
        let mut s = Seen::default();
        let says = |part: Value| json!({"type": "assistant", "message": {"content": [part]}});
        let step = || says(json!({"type": "tool_use", "name": "Bash"}));
        let text = |t: &str| says(json!({"type": "text", "text": t}));
        assert_eq!(note(&mut s, &text("Looking.")), None);
        assert_eq!(note(&mut s, &step()).as_deref(), Some("Looking."));
        assert_eq!(note(&mut s, &step()), None);
        note(&mut s, &text("**Verdict:** Ready."));
        note(&mut s, &text("One remark."));
        note(
            &mut s,
            &json!({"type": "result", "total_cost_usd": 0.5, "usage": {
            "input_tokens": 12, "cache_creation_input_tokens": 11_439,
            "cache_read_input_tokens": 50_715, "output_tokens": 2_708}}),
        );
        let all = (s.steps, s.doing.as_str(), s.last.as_str());
        assert_eq!(all, (2, "Looking.", "**Verdict:** Ready.\n\nOne remark."));
        let tokens = Tokens {
            input: 62_166,
            cached: 50_715,
            output: 2_708,
        };
        assert_eq!((s.tokens, s.cost), (Some(tokens), Some(0.5)));
    }
}
