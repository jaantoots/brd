//! An independent reviewer's view of an item: should you put your name to it and ask for approval?
//!
//! It is Codex or Claude, on what `packet` gathers and nothing else: none of your config, memories or
//! apps, no network, and no way to pass it a word of context. `charter.md` says what it judges by, and
//! `setup.md` what it finds where.

mod claude;
mod codex;
mod packet;
mod said;

use std::fs::File;
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::fs::DirBuilderExt as _;
use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::Mutex;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use brd_model::*;
use serde_json::Value;

use crate::review::repo;
use crate::store::{self, Judgement, Store};

const PROMPT: &str = concat!(include_str!("charter.md"), "\n", include_str!("setup.md"));

/// How often it is noted how far a run is.
const BEAT: Duration = Duration::from_secs(5);
const LIMIT: Duration = Duration::from_secs(30 * 60);

/// A run that has been noted, and has yet to be made.
pub struct Run {
    pub id: i64,
    about: Detail,
    with: Reviewer,
    /// The session that asked for it, which hears of it from us.
    asker: Option<String>,
}

/// What is known of a run while it goes on.
#[derive(Default)]
struct Seen {
    steps: u32,
    doing: String,
    /// What it said last, which is its report if nothing comes after.
    last: String,
    tokens: Option<Tokens>,
    cost: Option<f64>,
}

/// Note that an item is being judged. Refused when it is already, or has nothing to judge.
pub fn start(
    store: &mut Store,
    item: i64,
    with: Reviewer,
    asker: Option<&str>,
) -> store::Result<Run> {
    let about = store.detail(item)?;
    if !about.row.prs.iter().any(|p| p.pr.state.live()) {
        let why = format!("{} has no open PR", about.row.name());
        return Err(store::Error::BadRequest(why));
    }
    let id = store.start_judging(about.row.id, with.model())?;
    let asker = asker.map(String::from);
    Ok(Run {
        id,
        about,
        with,
        asker,
    })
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
        cost: seen.cost,
    };
    let mut store = store.lock().expect("store lock");
    store.judged(run.id, &judgement, run.asker.as_deref())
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
    // Its own, as another's would lead it.
    let last = (run.about.judgings.iter()).find(|j| {
        matches!(j.state, Judged::Ready | Judged::NotReady) && j.model == run.with.model()
    });
    *prs = packet::gather(&run.about, last, &dir.0)?;
    if begun.elapsed() > LIMIT {
        return Err("the PRs took too long to fetch".into());
    }
    let log = repo::cache()
        .join("judge")
        .join(format!("{}-{}.jsonl", run.id, std::process::id()));
    let text = ask(run.with, &dir.0, &log, seen, child, hear)?;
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
    with: Reviewer,
    dir: &Path,
    log: &Path,
    seen: &Mutex<Seen>,
    child: &Mutex<Option<Child>>,
    hear: &impl Fn(&str),
) -> Result<String, String> {
    let name = with.name();
    let cannot = |e: std::io::Error| format!("cannot write {}: {e}", log.display());
    let mut log_to = File::create(log).map_err(cannot)?;
    let (mut command, note): (_, fn(&mut Seen, &Value) -> Option<String>) = match with {
        Reviewer::Codex => (codex::command(), codex::note),
        Reviewer::Claude => (claude::command(dir)?, claude::note),
    };
    let mut run = command
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(log_to.try_clone().map_err(cannot)?)
        .spawn()
        .map_err(|e| format!("cannot run {name}: {e}"))?;
    let out = run.stdout.take().expect("a pipe");
    *child.lock().expect("child lock") = Some(run);
    for line in BufReader::new(out).lines().map_while(Result::ok) {
        let _ = writeln!(log_to, "{line}");
        let Ok(e) = serde_json::from_str(&line) else {
            continue;
        };
        if let Some(says) = note(&mut seen.lock().expect("run lock"), &e) {
            hear(&says);
        }
    }
    let run = child.lock().expect("child lock").take();
    let done = run.expect("it was started").wait();
    let done = done.map_err(|e| format!("{name}: {e}"))?;
    if !done.success() {
        return Err(format!("{name} failed; its log is {}", log.display()));
    }
    Ok(std::mem::take(&mut seen.lock().expect("run lock").last))
}

/// What the reviewer is told, naming the tool that it opens images with.
fn prompt(view: &str) -> String {
    PROMPT.replace("{view}", view)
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
}
