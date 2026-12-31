//! Starts a coding agent on an item, in a pane of its track's herdr workspace, and types to one that runs.

use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use brd_model::*;
use serde_json::Value;

/// How long a new pane may take until its agent runs.
const START: Duration = Duration::from_secs(20);

fn herdr(args: &[&str]) -> Result<Value, String> {
    // Some commands have nothing to say.
    let v = serde_json::from_str::<Value>(&output(args)?).unwrap_or_default();
    Ok(v["result"].clone())
}

fn output(args: &[&str]) -> Result<String, String> {
    let out = (Command::new("herdr").args(args).output()).map_err(|e| match e.kind() {
        ErrorKind::NotFound => "herdr is not installed".into(),
        _ => format!("herdr: {e}"),
    })?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    let error = serde_json::from_str::<Value>(&said).unwrap_or_default();
    let message = error["error"]["message"].as_str().unwrap_or(said.trim());
    Err(format!("herdr: {message}"))
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().into()
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// Claude as it is signed in, then as each account under `~/.claude-auth`, then Codex.
fn agents(accounts: &Path) -> Vec<Agent> {
    let mut names: Vec<String> = (std::fs::read_dir(accounts).into_iter().flatten().flatten())
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.'))
        .collect();
    names.sort();
    let agent = |kind: &str, account| Agent {
        kind: kind.into(),
        account,
    };
    let claude = [None].into_iter().chain(names.into_iter().map(Some));
    (claude.map(|a| agent("claude", a)))
        .chain([agent("codex", None)])
        .collect()
}

fn accounts() -> std::path::PathBuf {
    Path::new(&std::env::var("HOME").unwrap_or_default()).join(".claude-auth")
}

/// Lower-case words with one space between, to compare names however they are written.
fn words(s: &str) -> String {
    let s = s.to_lowercase().replace(['\'', '’'], "");
    let all: Vec<&str> = (s.split(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .collect();
    all.join(" ")
}

/// What an item's workspace can be named after, its own names first, and what to name a new one:
/// its track, else its epic, else its board.
fn names(r: &Row, board: &Board) -> (Vec<String>, String) {
    let epic = r.parent.as_ref().map(|p| p.title.clone());
    let own = [r.doc.clone(), Some(r.title.clone())];
    let all = own
        .into_iter()
        .chain([epic.clone(), Some(board.name.clone())]);
    let track = match r.doc.is_some() || r.kind == "epic" {
        true => r.title.clone(),
        false => epic.unwrap_or_else(|| board.name.clone()),
    };
    (all.flatten().collect(), track)
}

/// The label that is one of the names, else the longest that is a phrase in one. A name counts
/// before those after it.
fn fit(labels: &[String], names: &[String]) -> Option<usize> {
    names.iter().map(|n| words(n)).find_map(|name| {
        (labels.iter().map(|l| words(l)).enumerate())
            .filter(|(_, l)| !l.is_empty() && format!(" {name} ").contains(&format!(" {l} ")))
            .max_by_key(|(i, l)| (l.len(), std::cmp::Reverse(*i)))
            .map(|(i, _)| i)
    })
}

struct Workspace {
    id: String,
    tab: String,
}

/// The item's workspace, else none and the label for a new one, which starts in the board's docs.
fn find(r: &Row, board: &Board) -> Result<(Option<Workspace>, String), String> {
    let got = herdr(&["workspace", "list"])?;
    let all = list(&got["workspaces"]);
    let labels: Vec<String> = all.iter().map(|w| text(&w["label"])).collect();
    let (names, track) = names(r, board);
    match fit(&labels, &names) {
        Some(i) => {
            let w = Workspace {
                id: text(&all[i]["workspace_id"]),
                tab: text(&all[i]["active_tab_id"]),
            };
            Ok((Some(w), labels[i].clone()))
        }
        None if board.sources.docs.is_none() => {
            Err(format!("open a herdr workspace named '{track}' first"))
        }
        None => Ok((None, track)),
    }
}

/// Which agents there are, and the workspace an item's would start in.
pub fn offer(r: &Row, board: &Board) -> Result<Launch, String> {
    let (found, workspace) = find(r, board)?;
    Ok(Launch {
        agents: agents(&accounts()),
        workspace,
        new: found.is_none(),
    })
}

/// The largest pane of a layout and the way to split it. A cell is about twice as high as wide.
fn split(layout: &Value) -> Option<(String, &'static str)> {
    let size = |p: &Value| {
        let side = |s| p["rect"][s].as_u64().unwrap_or(0);
        (side("width"), side("height"))
    };
    let p = (list(&layout["panes"]).iter()).max_by_key(|p| size(p).0 * size(p).1)?;
    let (w, h) = size(p);
    let way = if w > 2 * h { "right" } else { "down" };
    Some((text(&p["pane_id"]), way))
}

/// A new pane in that workspace, with these variables in its environment.
fn pane(
    found: Option<Workspace>,
    label: &str,
    board: &Board,
    env: &[String],
) -> Result<String, String> {
    let new = |args: &[&str]| {
        let env = env.iter().flat_map(|e| ["--env", e.as_str()]);
        let args: Vec<&str> = (args.iter().copied())
            .chain(["--no-focus"])
            .chain(env)
            .collect();
        herdr(&args)
    };
    let Some(w) = found else {
        let cwd = board.sources.docs.as_ref().map_or("", |d| &d.root);
        let got = new(&["workspace", "create", "--label", label, "--cwd", cwd])?;
        return Ok(text(&got["root_pane"]["pane_id"]));
    };
    let panes = herdr(&["pane", "list", "--workspace", &w.id])?;
    let panes = list(&panes["panes"]);
    let any = (panes.iter())
        .find(|p| text(&p["tab_id"]) == w.tab)
        .ok_or_else(|| format!("herdr: '{label}' has no pane to split"))?;
    let layout = herdr(&["pane", "layout", "--pane", &text(&any["pane_id"])])?;
    let (at, way) = split(&layout["layout"]).ok_or("herdr: the tab has no pane to split")?;
    // Where the workspace works, which can be a worktree.
    let beside = panes.iter().find(|p| text(&p["pane_id"]) == at);
    let cwd = text(&beside.unwrap_or(any)["cwd"]);
    let got = new(&[
        "pane",
        "split",
        "--pane",
        &at,
        "--direction",
        way,
        "--cwd",
        &cwd,
    ])?;
    Ok(text(&got["pane"]["pane_id"]))
}

/// The prompt, after a line that says which item it is about.
fn preface(r: &Row, prompt: &str) -> String {
    let name = r.name();
    let title = r.title.split_whitespace().collect::<Vec<_>>().join(" ");
    let show = name.trim_start_matches('#');
    format!(
        "{name} \"{title}\" (`brd show {show}`)\n\n{}",
        prompt.trim()
    )
}

/// What a new pane's shell runs, with your aliases. The agent holds its prompt from the start, so
/// that a question it opens with, such as whether to trust a hook, doesn't take the prompt for an
/// answer.
fn command(kind: &str) -> &'static str {
    match kind {
        "claude" => r#"claude "$BRD_PROMPT""#,
        _ => r#"codex -c check_for_update_on_startup=false "$BRD_PROMPT""#,
    }
}

/// Start an agent on an item with a prompt. Its pane stays if it doesn't come up.
pub fn launch(r: &Row, board: &Board, p: &Prompt) -> Result<(), String> {
    if p.text.trim().is_empty() {
        return Err("the prompt is empty".into());
    }
    if !agents(&accounts()).contains(&p.agent) {
        return Err(format!("no agent '{}'", p.agent.words()));
    }
    let mut env = vec![
        format!("BRD_PROMPT={}", preface(r, &p.text)),
        // A worktree may have no `.brd` to say it.
        format!("BRD_BOARD={}", board.slug),
    ];
    if let Some(name) = &p.agent.account {
        let dir = accounts().join(name);
        env.push(format!("CLAUDE_SECURESTORAGE_CONFIG_DIR={}", dir.display()));
    }
    let (found, label) = find(r, board)?;
    if label != p.workspace {
        return Err(format!("it would start in '{label}' now; ⏎ again"));
    }
    let pane = pane(found, &label, board, &env)?;
    herdr(&["pane", "run", &pane, command(&p.agent.kind)])?;
    let since = Instant::now();
    while herdr(&["pane", "get", &pane])?["pane"]["agent"] != p.agent.kind.as_str() {
        if since.elapsed() > START {
            return Err(format!("{} didn't start; see its pane", p.agent.kind));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(())
}

/// How long Claude may take to put a draft aside.
const STASH: Duration = Duration::from_secs(2);

/// Type a message into the pane that a Claude session runs in, and submit it. What you have typed there and
/// not sent is stashed first, as it would go with it; Claude puts it back after.
pub fn type_to(session: &str, message: &str) -> Result<(), String> {
    let got = herdr(&["agent", "list"])?;
    let pane = (list(&got["agents"]).iter())
        .find(|a| a["agent_session"]["value"] == session)
        .map(|a| text(&a["pane_id"]))
        .ok_or("the session has no pane")?;
    let look = || {
        let read = ["--source", "visible", "--format", "ansi"];
        let screen = output(&[&["agent", "read", &pane][..], &read].concat())?;
        prompt(&screen).ok_or_else(|| "it shows no prompt".to_string())
    };
    let now = look()?;
    if now.draft {
        // There is room for one, and a second would replace it.
        if now.stashed {
            return Err("it has a draft and a stashed one".into());
        }
        herdr(&["agent", "send-keys", &pane, "ctrl+s"])?;
        let since = Instant::now();
        while look()?.draft {
            if since.elapsed() > STASH {
                return Err("its draft can't be stashed".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    // It refuses while the agent asks something, such as for a permission.
    herdr(&["agent", "prompt", &pane, message]).map(drop)
}

#[derive(Debug, PartialEq)]
struct Input {
    /// Something is typed in it and not sent.
    draft: bool,
    /// Another draft is put aside.
    stashed: bool,
}

/// Claude's prompt, if the screen shows it, and not in shell mode, whose drafts a stash loses. A suggestion in
/// it is grey, and gives way to what is typed.
fn prompt(screen: &str) -> Option<Input> {
    let lines: Vec<Vec<(char, bool)>> = screen.lines().map(shown).collect();
    let starts = |i: usize, c| lines[i].first().is_some_and(|(x, _)| *x == c);
    let top = (1..lines.len()).rfind(|&i| starts(i, '❯') && starts(i - 1, '─'))?;
    let end = (top + 1..lines.len()).find(|&i| starts(i, '─'))?;
    let mut held = lines[top][1..]
        .iter()
        .chain(lines[top + 1..end].iter().flatten());
    let says = |l: &Vec<(char, bool)>| l.iter().map(|(c, _)| c).collect::<String>();
    Some(Input {
        draft: held.any(|(c, grey)| !grey && !c.is_whitespace()),
        stashed: (lines[..top].iter()).any(|l| says(l).trim_end().ends_with("draft stashed")),
    })
}

/// The characters of a line of a terminal, and whether each is grey.
fn shown(line: &str) -> Vec<(char, bool)> {
    let (mut out, mut grey) = (vec![], false);
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        let style = (rest.strip_prefix("\x1b[")).and_then(|r| r.split_once('m'));
        if let Some((style, after)) = style {
            let rgb: Vec<&str> = style.split(';').collect();
            grey = matches!(rgb[..], ["38", "2", r, g, b] if r == g && g == b);
            rest = after;
            continue;
        }
        out.push((c, grey));
        rest = &rest[c.len_utf8()..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn strings(all: &[&str]) -> Vec<String> {
        all.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_workspace_is_found_by_the_name_of_the_track() {
        let labels = strings(&[
            "assistant",
            "shared assistant",
            "drafts and small acts",
            "On call",
        ]);
        let find = |names: &[&str]| fit(&labels, &strings(names));
        assert_eq!(find(&["drafts-and-small-acts"]), Some(2));
        // A phrase of it will do, the longest first, but not part of a word.
        assert_eq!(find(&["The shared assistant holds turns"]), Some(1));
        assert_eq!(find(&["Assistants"]), None);
        // Its own name before its epic's or its board's.
        assert_eq!(find(&["An assistant", "Drafts and small acts"]), Some(0));
        assert_eq!(find(&["It broke", "On call"]), Some(3));
        assert_eq!(
            fit(&strings(&["", "whats new"]), &strings(&["What's new"])),
            Some(1)
        );
    }

    #[test]
    fn the_largest_pane_is_split_along_its_longer_side() {
        let pane =
            |id: &str, w: u64, h: u64| json!({"pane_id": id, "rect": {"width": w, "height": h}});
        let at = |panes: Value| split(&json!({ "panes": panes })).unwrap();
        assert_eq!(at(json!([pane("a", 180, 56)])), ("a".into(), "right"));
        let two = json!([pane("a", 47, 28), pane("b", 46, 56)]);
        assert_eq!(at(two), ("b".into(), "down"));
        assert_eq!(split(&json!({"panes": []})), None);
    }

    #[test]
    fn a_ticket_key_is_no_name_of_a_track() {
        let mut s = crate::store::Store::open_in_memory("web").unwrap();
        let new = NewBoard {
            slug: "pa".into(),
            name: Some("PA".into()),
        };
        let board = s.create_board(new).unwrap();
        let new = NewItem {
            title: "Drafts".into(),
            ..Default::default()
        };
        let id = s.create_item("pa", new).unwrap().id;
        let mut r = s.row(id).unwrap();
        r.key = Some("PA-1".into());
        let at = |r: &Row| fit(&strings(&["PA", "drafts"]), &names(r, &board).0);
        assert_eq!(at(&r), Some(1));
        r.title = "Other".into();
        assert_eq!(at(&r), Some(0));
        assert_eq!(names(&r, &board).1, "PA");
    }

    #[test]
    fn a_draft_is_told_from_a_suggestion() {
        let grey = "\x1b[0m\x1b[38;2;95;95;95m";
        let rule = "\x1b[0m\x1b[38;2;138;138;138m─────\x1b[0m\r";
        let at = |above: &str, held: &str| {
            let screen = format!("❯ said before\r\n{above}\r\n{rule}\n{held}\r\n{rule}\n  5h 1%");
            prompt(&screen).map(|p| (p.draft, p.stashed))
        };
        let draft = |held: &str| at("", held).map(|p| p.0);
        assert_eq!(draft("❯\u{a0}"), Some(false));
        assert_eq!(draft(&format!("{grey}❯\u{a0}\x1b[0m")), Some(false));
        // What it suggests, which can wrap.
        let suggested = format!("❯\u{a0}{grey}fix the tests\x1b[0m\r\n  {grey}and commit\x1b[0m");
        assert_eq!(draft(&suggested), Some(false));

        assert_eq!(draft("❯\u{a0}a draft"), Some(true));
        assert_eq!(draft("❯\u{a0}\r\n  on its second line"), Some(true));
        let working = format!("{grey}❯\u{a0}\x1b[0mwhile it works");
        assert_eq!(draft(&working), Some(true));
        let command = "❯\u{a0}\x1b[0m\x1b[38;2;76;76;238m/model\x1b[0m";
        assert_eq!(draft(command), Some(true));

        let stashed = format!("   {grey}◐ medium · /effort · draft stashed\x1b[0m");
        assert_eq!(at(&stashed, "❯\u{a0}"), Some((false, true)));
        assert_eq!(at(&stashed, "❯\u{a0}another"), Some((true, true)));

        // Shell mode, and a menu in place of the prompt.
        assert_eq!(draft("\x1b[0m\x1b[38;2;217;0;128m!\u{a0}\x1b[0mls"), None);
        let menu = "▔▔▔\n  Select model\n❯ 1. Default\n  2. Opus";
        assert_eq!(prompt(menu), None);
        assert_eq!(prompt(""), None);
    }

    #[test]
    fn claude_is_offered_as_each_account() {
        let dir = tempfile::tempdir().unwrap();
        for a in ["b@x.com", "a@x.com", ".hidden"] {
            std::fs::create_dir(dir.path().join(a)).unwrap();
        }
        let words = |all: Vec<Agent>| all.iter().map(Agent::words).collect::<Vec<_>>();
        let all = words(agents(dir.path()));
        assert_eq!(all, ["claude", "claude a@x.com", "claude b@x.com", "codex"]);
        assert_eq!(words(agents(&dir.path().join("none"))), ["claude", "codex"]);
    }
}
