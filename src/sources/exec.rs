//! Signals from a configured command: anything that can print a JSON line can mark an item.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::Result;
use brd_model::*;

const TIMEOUT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 20 });

pub fn run(src: &ExecSource, cwd: Option<&str>) -> Result<Vec<Signal>> {
    let mut cmd = Command::new("sh");
    cmd.args(["-c", &src.command])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(d) = cwd {
        cmd.current_dir(d);
    }
    // Its own process group, so a timeout can end whatever it started too.
    cmd.process_group(0);
    let mut child = cmd.spawn().map_err(|e| format!("{}: {e}", src.name))?;
    let mut pipe = child.stdout.take().expect("piped");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut s = String::new();
        let _ = tx.send(pipe.read_to_string(&mut s).map(|_| s));
    });
    // One deadline for the output, which ends when everything holding it has exited, and the exit.
    let deadline = Instant::now() + TIMEOUT;
    let out = rx.recv_timeout(TIMEOUT);
    let status = loop {
        match child.try_wait().map_err(|e| format!("{}: {e}", src.name))? {
            Some(s) if out.is_ok() => break Some(s),
            _ if out.is_err() || Instant::now() >= deadline => {
                let group = format!("-{}", child.id());
                let _ = Command::new("kill").args(["-9", "--", &group]).status();
                let _ = child.wait();
                break None;
            }
            _ => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let Some(status) = status else {
        return Err(format!("{}: took over {}s", src.name, TIMEOUT.as_secs()));
    };
    let out = out
        .map_err(|_| format!("{}: took over {}s", src.name, TIMEOUT.as_secs()))?
        .map_err(|e| format!("{}: {e}", src.name))?;
    if !status.success() {
        return Err(format!("{}: {status}", src.name));
    }
    parse(&src.name, &out)
}

fn parse(name: &str, out: &str) -> Result<Vec<Signal>> {
    out.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let s: Signal = serde_json::from_str(l).map_err(|e| format!("{name}: {e}"))?;
            Ok(Signal {
                source: name.into(),
                url: s
                    .url
                    .filter(|u| u.starts_with("http://") || u.starts_with("https://")),
                ..s
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(command: &str) -> ExecSource {
        ExecSource {
            name: "dev".into(),
            command: command.into(),
        }
    }

    #[test]
    fn reads_lines_and_reports_failure() {
        let ok = run(
            &src(r#"echo '{"item":"PA-1","name":"buyer","state":"ok","url":"javascript:x"}'"#),
            None,
        )
        .unwrap();
        assert_eq!(
            (ok[0].source.as_str(), ok[0].state, &ok[0].url),
            ("dev", SignalState::Ok, &None)
        );
        assert!(run(&src("exit 3"), None).unwrap_err().contains("3"));
        assert!(run(&src("echo nope"), None).is_err());
        // A child left behind holding the output doesn't hold us.
        let slow = run(&src("sleep 30 & exit 0"), None).unwrap_err();
        assert!(slow.contains("took over"), "{slow}");
        let quiet = run(&src("exec >&-; sleep 30"), None).unwrap_err();
        assert!(quiet.contains("took over"), "{quiet}");
    }
}
