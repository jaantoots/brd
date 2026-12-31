//! An independent reviewer's view of an item: should you put your name to it and ask for approval?
//!
//! It is Codex, on what `packet` gathers and nothing else: none of your config, memories or apps, no
//! network, and no way to pass it a word of context. `charter.md` says what it judges by, and `setup.md`
//! what it finds where.

mod packet;
mod said;

use std::fs::File;
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::fs::DirBuilderExt as _;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use brd_model::*;
use serde_json::Value;

use crate::review::repo;
use crate::store::{self, Judgement, Store};

const PROMPT: &str = concat!(include_str!("charter.md"), "\n", include_str!("setup.md"));
const MODEL: &str = "gpt-6.3-astra";
/// Dollars for a million tokens: input, cached input, output. From
/// <https://developers.openai.com/api/docs/pricing>, for requests of up to 272k tokens, which is all
/// that Codex gives the model.
const PRICES: [f64; 3] = [8.0, 0.4, 40.0];

/// How often it is noted how far a run is.
const BEAT: Duration = Duration::from_secs(5);
const LIMIT: Duration = Duration::from_secs(30 * 60);

/// A run that has been noted, and has yet to be made.
pub struct Run {
    pub id: i64,
    about: Detail,
    /// The session that asked for it, which hears of it from us.
    asker: Option<String>,
}

/// What is known of a run while it goes on.
#[derive(Default)]
struct Seen {
    steps: u32,
    doing: String,
    tokens: Option<Tokens>,
}

/// Note that an item is being judged. Refused when it is already, or has nothing to judge.
pub fn start(store: &mut Store, item: i64, asker: Option<&str>) -> store::Result<Run> {
    let about = store.detail(item)?;
    if !about.row.prs.iter().any(|p| p.pr.state.live()) {
        let why = format!("{} has no open PR", about.row.name());
        return Err(store::Error::BadRequest(why));
    }
    let id = store.start_judging(about.row.id, MODEL)?;
    let asker = asker.map(String::from);
    Ok(Run { id, about, asker })
}

/// Make the run, which takes minutes, and keep what comes of it. `hear` is told what the reviewer says.
pub fn finish(store: &Mutex<Store>, run: &Run, hear: impl Fn(&str) + Sync) -> store::Result<()> {
    let seen = Mutex::new(Seen::default());
    let child: Mutex<Option<Child>> = Mutex::default();
    let begun = Instant::now();
    let mut prs = vec![];
    let (done, wait) = channel::<()>();
    let mut verdict = std::thread::scope(|s| {
        s.spawn(|| {
            let wait = wait;
            while wait.recv_timeout(BEAT) == Err(RecvTimeoutError::Timeout) {
                // No longer said to run, whatever it is that holds it up.
                if begun.elapsed() > LIMIT {
                    if let Some(c) = child.lock().expect("child lock").as_mut() {
                        let _ = c.kill();
                    }
                    continue;
                }
                let (steps, doing) = {
                    let s = seen.lock().expect("run lock");
                    (s.steps, s.doing.clone())
                };
                let noted =
                    (store.lock().expect("store lock")).judging_goes_on(run.id, steps, &doing);
                if let Err(e) = noted {
                    eprintln!("brd: judging: {e}");
                }
            }
        });
        let _done = done;
        judge(run, begun, &seen, &child, &mut prs, &hear)
    });
    if verdict.is_err() && begun.elapsed() > LIMIT {
        verdict = Err(format!("stopped after {} minutes", LIMIT.as_secs() / 60));
    }
    let seen = seen.into_inner().expect("run lock");
    let judgement = Judgement {
        verdict,
        prs,
        steps: seen.steps,
        tokens: seen.tokens,
        cost: seen.tokens.map(cost),
    };
    let mut store = store.lock().expect("store lock");
    store.judged(run.id, &judgement, run.asker.as_deref())
}

fn cost(t: Tokens) -> f64 {
    let [input, cached, output] = PRICES;
    let new = t.input.saturating_sub(t.cached);
    (new as f64 * input + t.cached as f64 * cached + t.output as f64 * output) / 1e6
}

fn judge(
    run: &Run,
    begun: Instant,
    seen: &Mutex<Seen>,
    child: &Mutex<Option<Child>>,
    prs: &mut Vec<(PrId, String)>,
    hear: &impl Fn(&str),
) -> Result<(bool, String), String> {
    let dir = Packet::new(run.id)?;
    let last =
        (run.about.judgings.iter()).find(|j| matches!(j.state, Judged::Ready | Judged::NotReady));
    *prs = packet::gather(&run.about, last, &dir.0)?;
    if begun.elapsed() > LIMIT {
        return Err("the PRs took too long to fetch".into());
    }
    let log = repo::cache()
        .join("judge")
        .join(format!("{}-{}.jsonl", run.id, std::process::id()));
    let text = ask(&dir.0, &log, seen, child, hear)?;
    let no_verdict = || format!("the reviewer gave no verdict; its log is {}", log.display());
    let ready = verdict(&text).ok_or_else(no_verdict)?;
    Ok((ready, text))
}

/// A directory of its own, for as long as the run.
struct Packet(std::path::PathBuf);

impl Packet {
    fn new(run: i64) -> Result<Self, String> {
        let name = format!("brd-judge-{}-{run}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        // The requester's words are in it.
        let made = std::fs::DirBuilder::new().mode(0o700).create(&dir);
        made.map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        Ok(Self(dir))
    }
}

impl Drop for Packet {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Put it to the reviewer. Gives its last words.
fn ask(
    dir: &Path,
    log: &Path,
    seen: &Mutex<Seen>,
    child: &Mutex<Option<Child>>,
    hear: &impl Fn(&str),
) -> Result<String, String> {
    let answer = dir.join("answer.md");
    let cannot = |e: std::io::Error| format!("cannot write {}: {e}", log.display());
    let mut log_to = File::create(log).map_err(cannot)?;
    let mut codex = Command::new("codex");
    codex
        .args(["exec", "--ignore-user-config", "--ignore-rules"])
        .args(["--no-read-memories", "--web-search", "disabled"])
        .args([
            "--no-subagents",
            "--disable",
            "apps",
            "--disable",
            "plugins",
        ])
        .args(["-s", "read-only", "--skip-git-repo-check", "--ephemeral"])
        .args(["-m", MODEL, "--effort", "high", "--json", "-o"])
        .arg(&answer)
        .args(["--", PROMPT])
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(log_to.try_clone().map_err(cannot)?);
    let mut run = codex
        .spawn()
        .map_err(|e| format!("cannot run codex: {e}"))?;
    let out = run.stdout.take().expect("a pipe");
    *child.lock().expect("child lock") = Some(run);
    for line in BufReader::new(out).lines().map_while(Result::ok) {
        let _ = writeln!(log_to, "{line}");
        let Ok(e) = serde_json::from_str(&line) else {
            continue;
        };
        if let Some(says) = seen.lock().expect("run lock").note(&e) {
            hear(&says);
        }
    }
    let run = child.lock().expect("child lock").take();
    let done = run.expect("it was started").wait();
    let done = done.map_err(|e| format!("codex: {e}"))?;
    if !done.success() {
        return Err(format!("codex failed; its log is {}", log.display()));
    }
    let text = std::fs::read_to_string(&answer).unwrap_or_default();
    Ok(text.trim().into())
}

impl Seen {
    /// Take in an event of Codex's. Gives what the reviewer says in it, short of its verdict.
    fn note(&mut self, e: &Value) -> Option<String> {
        let item = &e["item"];
        match (e["type"].as_str()?, item["type"].as_str()) {
            ("item.completed", Some("command_execution")) => self.steps += 1,
            ("item.completed", Some("tool_call")) if item["tool"] == "view_image" => {
                self.steps += 1;
            }
            ("item.completed", Some("agent_message")) if item["phase"] == "commentary" => {
                self.doing = item["text"].as_str()?.trim().into();
                return Some(self.doing.clone());
            }
            ("turn.completed", _) => {
                let n = |name: &str| e["usage"][name].as_u64();
                self.tokens = Some(Tokens {
                    input: n("input_tokens")?,
                    cached: n("cached_input_tokens").unwrap_or(0),
                    output: n("output_tokens")?,
                });
            }
            _ => {}
        }
        None
    }
}

/// Whether its first line says that it is ready.
fn verdict(text: &str) -> Option<bool> {
    let says = text.lines().next()?.strip_prefix("**Verdict:** ")?;
    match says.trim_end().trim_end_matches('.') {
        "Ready" => Some(true),
        "Not ready" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_verdict_is_the_first_line() {
        assert_eq!(verdict("**Verdict:** Ready."), Some(true));
        assert_eq!(verdict("**Verdict:** Not ready. \n\nWhy"), Some(false));
        for no in [
            "",
            "**Verdict:** Ready, mostly.",
            "So:\n**Verdict:** Ready.",
        ] {
            assert_eq!(verdict(no), None, "{no}");
        }
    }

    #[test]
    fn a_run_is_followed_by_its_events() {
        let mut s = Seen::default();
        let item = |i: Value| json!({"type": "item.completed", "item": i});
        let said = s.note(&item(
            json!({"type": "agent_message", "phase": "commentary", "text": "Looking."}),
        ));
        assert_eq!(said.as_deref(), Some("Looking."));
        // A command is also a call of the tool that runs it.
        s.note(&item(json!({"type": "tool_call", "tool": "exec"})));
        s.note(&item(json!({"type": "command_execution"})));
        s.note(&item(json!({"type": "tool_call", "tool": "view_image"})));
        let last = json!({"type": "agent_message", "phase": "final_answer", "text": "x"});
        assert_eq!(s.note(&item(last)), None);
        s.note(&json!({"type": "turn.completed", "usage": {
            "input_tokens": 627_858, "cached_input_tokens": 564_263, "output_tokens": 1_909}}));
        assert_eq!((s.steps, s.doing.as_str()), (2, "Looking."));
        assert_eq!(format!("{:.2}", cost(s.tokens.unwrap())), "0.81");
    }
}
