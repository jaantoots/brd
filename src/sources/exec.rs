//! Signals from a configured command: anything that can print a JSON line can mark an item.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::Result;
use brd_model::*;

const TIMEOUT: Duration = Duration::from_secs(20);

pub fn run(src: &ExecSource, cwd: Option<&str>) -> Result<Vec<Signal>> {
    let mut cmd = Command::new("sh");
    cmd.args(["-c", &src.command])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(d) = cwd {
        cmd.current_dir(d);
    }
    let mut child = cmd.spawn().map_err(|e| format!("{}: {e}", src.name))?;
    let mut pipe = child.stdout.take().expect("piped");
    // Read on the side, so a command that prints a lot can't block on a full pipe.
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        pipe.read_to_string(&mut s).map(|_| s)
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) => break s,
            None if started.elapsed() > TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{}: took over {}s", src.name, TIMEOUT.as_secs()));
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    if !status.success() {
        return Err(format!("{}: {status}", src.name));
    }
    let out = reader
        .join()
        .map_err(|_| format!("{}: output unreadable", src.name))?
        .map_err(|e| format!("{}: {e}", src.name))?;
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
    }
}
