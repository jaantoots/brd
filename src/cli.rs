//! Command-line interface. Writes go straight to the SQLite store; no server needed.

use std::io::IsTerminal;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use serde_json::Value;

use crate::model::*;
use crate::store::Store;

#[derive(Parser)]
#[command(name = "brd", version, about = "Local kanban board: CLI + web UI", after_help = FIELDS_HELP)]
pub struct Cli {
    /// SQLite database path [default: $XDG_DATA_HOME/brd/brd.db]
    #[arg(long, env = "BRD_DB", global = true)]
    db: Option<PathBuf>,
    /// Board slug [default: nearest .brd file, else the only board]
    #[arg(short, long, env = "BRD_BOARD", global = true)]
    board: Option<String>,
    #[command(subcommand)]
    cmd: Cmd,
}

const FIELDS_HELP: &str = "\
Item fields:
  title        What the work is, in a few words. Rename it when the scope changes.
  description  Stable context: goal, scope, acceptance criteria, pointers. Rewrite it to
               stay accurate; don't append progress to it.
  status       The column the item is in (`brd mv`).
  note         Where things stand right now, in a line or two: progress, blocker, next step.
               Replace it on every update (`brd note`); don't accumulate entries.
  links        Slack threads, Jira issues, GitHub PRs, Sentry issues/alerts, or any URL.
  archived     Off the board: done a while ago, dropped or duplicate. Nothing is deleted;
               `brd ls --archived` shows it and `brd unarchive` restores it.

History: every edit is kept as a revision. `brd log <id>` shows each change to each field
with its time and actor (set $BRD_ACTOR to sign your changes). Fields never need to carry
their own history: overwrite them with the current state.";

#[derive(Subcommand)]
enum Cmd {
    /// Run the web UI + HTTP API on 127.0.0.1
    Serve {
        #[arg(long, default_value_t = 7777)]
        port: u16,
        /// Open the UI in a browser
        #[arg(long)]
        open: bool,
    },
    /// Manage boards
    #[command(subcommand)]
    Board(BoardCmd),
    /// Add an item to the board
    #[command(after_help = FIELDS_HELP)]
    Add {
        /// What the work is, in a few words
        title: String,
        /// Column key or name [default: first column]
        #[arg(short, long)]
        status: Option<String>,
        /// Stable context: goal, scope, acceptance criteria (markdown)
        #[arg(short, long = "desc")]
        description: Option<String>,
        /// Current state in a line or two: progress, blocker, next step
        #[arg(short, long)]
        note: Option<String>,
        /// Link URL (Slack, Jira, GitHub PR, Sentry, any URL); repeatable
        #[arg(short, long = "link")]
        links: Vec<String>,
    },
    /// List items grouped by column
    Ls {
        #[arg(short, long)]
        status: Option<String>,
        /// Include archived items
        #[arg(long)]
        archived: bool,
        #[arg(long)]
        json: bool,
    },
    /// Show one item
    Show {
        #[arg(value_parser = item_id)]
        id: i64,
        #[arg(long)]
        json: bool,
    },
    /// Edit title, description or note (each replaces the old value; `brd log` keeps it)
    #[command(after_help = FIELDS_HELP)]
    Edit {
        #[arg(value_parser = item_id)]
        id: i64,
        /// What the work is, in a few words
        #[arg(long)]
        title: Option<String>,
        /// Stable context: goal, scope, acceptance criteria (markdown); rewrite, don't append
        #[arg(short, long = "desc", conflicts_with = "edit")]
        description: Option<String>,
        /// Edit the description in $EDITOR
        #[arg(short, long)]
        edit: bool,
        /// Current state in a line or two; replaces the previous note
        #[arg(short, long)]
        note: Option<String>,
    },
    /// Move an item to a column (to the end, or before another item)
    Mv {
        #[arg(value_parser = item_id)]
        id: i64,
        status: String,
        #[arg(long, value_parser = item_id)]
        before: Option<i64>,
    },
    /// Replace an item's note with the current state (progress, blocker, next step).
    /// Previous notes stay in `brd log`, so don't repeat them.
    Note {
        #[arg(value_parser = item_id)]
        id: i64,
        text: String,
    },
    /// Link a Slack message, Jira issue, GitHub PR, Sentry issue/alert or URL
    Link {
        #[arg(value_parser = item_id)]
        id: i64,
        url: String,
        #[arg(long)]
        label: Option<String>,
    },
    /// Remove a link (by link id, see `brd show`)
    Unlink { link_id: i64 },
    /// Archive an item: take it off the board (done a while ago, dropped, duplicate).
    /// Nothing is deleted; `brd unarchive` restores it.
    Archive {
        #[arg(value_parser = item_id)]
        id: i64,
    },
    /// Restore an archived item
    Unarchive {
        #[arg(value_parser = item_id)]
        id: i64,
    },
    /// Show an item's full history: every change to every field, with time and actor
    Log {
        #[arg(value_parser = item_id)]
        id: i64,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum BoardCmd {
    /// Create a board
    New {
        slug: String,
        #[arg(long)]
        name: Option<String>,
        /// Columns as "key:Name,key2:Name 2"
        #[arg(long, default_value = "todo:To do,doing:Doing,review:Review,done:Done")]
        columns: String,
    },
    /// List boards
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// Show a board's columns and item counts
    Show { slug: Option<String> },
    /// Replace the column config ("key:Name,..."); colors/WIP limits of kept keys are preserved
    Columns { slug: String, spec: String },
    /// Rename a board
    Rename { slug: String, name: String },
    /// Show a board's config history
    History { slug: String },
}

fn item_id(s: &str) -> Result<i64, String> {
    s.trim_start_matches('#')
        .parse()
        .map_err(|_| format!("'{s}' is not an item id"))
}

fn db_path(flag: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(p) = flag {
        return Ok(p);
    }
    let data = match std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => {
            PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(".local/share")
        }
    };
    Ok(data.join("brd/brd.db"))
}

pub fn run(cli: Cli) -> Result<()> {
    let db = db_path(cli.db)?;
    // BRD_ACTOR lets agent sessions (e.g. claude, codex) sign their changes.
    let actor = std::env::var("BRD_ACTOR")
        .ok()
        .filter(|a| !a.trim().is_empty())
        .unwrap_or_else(|| "cli".into());
    if let Cmd::Serve { port, open } = cli.cmd {
        let store = Store::open(&db, "web")?;
        return tokio::runtime::Runtime::new()?.block_on(crate::server::serve(store, port, open));
    }
    let mut store = Store::open(&db, actor)?;
    let s = &mut store;
    let out = Out::new();
    match cli.cmd {
        Cmd::Serve { .. } => unreachable!(),
        Cmd::Board(cmd) => board_cmd(s, &out, cmd, cli.board)?,
        Cmd::Add {
            title,
            status,
            description,
            note,
            links,
        } => {
            let slug = resolve_board(s, cli.board)?;
            let item = s.create_item(
                &slug,
                NewItem {
                    title,
                    description,
                    status,
                    note,
                    links,
                },
            )?;
            println!("Created #{} in {slug}/{}", item.id, item.status);
        }
        Cmd::Ls {
            status,
            archived,
            json,
        } => {
            let slug = resolve_board(s, cli.board)?;
            let mut data = s.board_with_items(&slug, archived)?;
            if let Some(st) = &status {
                let key = data
                    .board
                    .columns
                    .iter()
                    .find(|c| &c.key == st || c.name.eq_ignore_ascii_case(st))
                    .map(|c| c.key.clone())
                    .with_context(|| format!("unknown status '{st}'"))?;
                data.items.retain(|i| i.status == key);
            }
            if json {
                print_json(&data.items)?;
            } else {
                print_board(&out, &data, status.is_some());
            }
        }
        Cmd::Show { id, json } => {
            let item = s.item(id)?;
            if json {
                print_json(&item)?;
            } else {
                print_item(&out, s, &item)?;
            }
        }
        Cmd::Edit {
            id,
            title,
            description,
            edit,
            note,
        } => {
            let description = if edit {
                Some(edit_in_editor(&s.item(id)?.description, id)?)
            } else {
                description
            };
            let item = s.patch_item(
                id,
                ItemPatch {
                    title,
                    description,
                    note,
                    ..Default::default()
                },
            )?;
            println!("#{} is at rev {}", item.id, item.rev);
        }
        Cmd::Mv { id, status, before } => {
            let item = s.patch_item(
                id,
                ItemPatch {
                    mv: Some(Move {
                        status,
                        before_id: before,
                    }),
                    ..Default::default()
                },
            )?;
            println!("Moved #{} to {}", item.id, item.status);
        }
        Cmd::Note { id, text } => {
            let item = s.patch_item(
                id,
                ItemPatch {
                    note: Some(text),
                    ..Default::default()
                },
            )?;
            println!("#{} is at rev {}", item.id, item.rev);
        }
        Cmd::Link { id, url, label } => {
            let link = s.add_link(id, &url, label)?;
            println!("Linked #{id}: [{}] {}", link.id, link_summary(&link));
        }
        Cmd::Unlink { link_id } => {
            let link = s.remove_link(link_id)?;
            println!(
                "Unlinked [{}] {} from #{}",
                link.id,
                link_summary(&link),
                link.item_id
            );
        }
        Cmd::Archive { id } => set_archived(s, id, true)?,
        Cmd::Unarchive { id } => set_archived(s, id, false)?,
        Cmd::Log { id, json } => {
            let history = s.item_history(id)?;
            if json {
                print_json(&history)?;
            } else {
                for e in &history {
                    print_history_entry(&out, e);
                }
            }
        }
    }
    Ok(())
}

fn set_archived(s: &mut Store, id: i64, archived: bool) -> Result<()> {
    let item = s.patch_item(
        id,
        ItemPatch {
            archived: Some(archived),
            ..Default::default()
        },
    )?;
    let what = if item.archived {
        "archived"
    } else {
        "restored"
    };
    println!("#{} {what}", item.id);
    Ok(())
}

fn board_cmd(s: &mut Store, out: &Out, cmd: BoardCmd, flag: Option<String>) -> Result<()> {
    match cmd {
        BoardCmd::New {
            slug,
            name,
            columns,
        } => {
            let b = s.create_board(NewBoard {
                slug,
                name,
                columns: Some(parse_columns(&columns)),
            })?;
            let keys: Vec<&str> = b.columns.iter().map(|c| c.key.as_str()).collect();
            println!("Created board {} ({})", b.slug, keys.join(", "));
        }
        BoardCmd::Ls { json } => {
            let boards = s.list_boards(false)?;
            if json {
                return print_json(&boards);
            }
            for b in boards {
                let n = s.board_with_items(&b.slug, false)?.items.len();
                println!("{:<20} {}  ({n} items)", out.bold(&b.slug), b.name);
            }
        }
        BoardCmd::Show { slug } => {
            let slug = match slug {
                Some(s) => s,
                None => resolve_board(s, flag)?,
            };
            let data = s.board_with_items(&slug, false)?;
            let b = &data.board;
            println!("{} ({}), rev {}", out.bold(&b.name), b.slug, b.rev);
            for c in &b.columns {
                let n = data.items.iter().filter(|i| i.status == c.key).count();
                let wip = c.wip_limit.map(|w| format!("/{w}")).unwrap_or_default();
                println!("  {:<12} {:<20} {n}{wip}", c.key, c.name);
            }
        }
        BoardCmd::Columns { slug, spec } => {
            let cur = s.board(&slug)?;
            let columns = parse_columns(&spec)
                .into_iter()
                .map(|mut c| {
                    if let Some(old) = cur.columns.iter().find(|o| o.key == c.key) {
                        c.color = old.color.clone();
                        c.wip_limit = old.wip_limit;
                    }
                    c
                })
                .collect();
            let b = s.patch_board(
                &slug,
                BoardPatch {
                    columns: Some(columns),
                    ..Default::default()
                },
            )?;
            println!("Board {} is at rev {}", b.slug, b.rev);
        }
        BoardCmd::Rename { slug, name } => {
            let b = s.patch_board(
                &slug,
                BoardPatch {
                    name: Some(name),
                    ..Default::default()
                },
            )?;
            println!("Board {} is now '{}'", b.slug, b.name);
        }
        BoardCmd::History { slug } => {
            for e in s.board_history(&slug)? {
                print_history_entry(out, &e);
            }
        }
    }
    Ok(())
}

/// `-b`/`$BRD_BOARD` > nearest `.brd` file > the only board.
fn resolve_board(s: &Store, flag: Option<String>) -> Result<String> {
    if let Some(b) = flag {
        return Ok(b);
    }
    let mut dir = std::env::current_dir()?;
    loop {
        let f = dir.join(".brd");
        if f.is_file() {
            let content = std::fs::read_to_string(&f)?;
            if let Some(slug) = content.lines().map(str::trim).find(|l| !l.is_empty()) {
                return Ok(slug.to_string());
            }
        }
        if !dir.pop() {
            break;
        }
    }
    let boards = s.list_boards(false)?;
    match boards.as_slice() {
        [only] => Ok(only.slug.clone()),
        [] => bail!("no boards yet: create one with `brd board new <slug>`"),
        many => {
            let slugs: Vec<&str> = many.iter().map(|b| b.slug.as_str()).collect();
            bail!(
                "which board? pass -b <slug>, set BRD_BOARD, or put the slug in a .brd file (boards: {})",
                slugs.join(", ")
            )
        }
    }
}

fn edit_in_editor(text: &str, id: i64) -> Result<String> {
    let path = std::env::temp_dir().join(format!("brd-{id}-{}.md", std::process::id()));
    std::fs::write(&path, text)?;
    let editor = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .unwrap_or_else(|_| "vi".into());
    let status = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("{editor} \"$1\""))
        .arg("sh")
        .arg(&path)
        .status()?;
    let result = std::fs::read_to_string(&path);
    let _ = std::fs::remove_file(&path);
    if !status.success() {
        bail!("editor exited with {status}");
    }
    Ok(result?)
}

fn print_json<T: serde::Serialize>(v: &T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(v)?);
    Ok(())
}

struct Out {
    color: bool,
}

impl Out {
    fn new() -> Self {
        Self {
            color: std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none(),
        }
    }
    fn style(&self, code: &str, s: &str) -> String {
        if self.color {
            format!("\x1b[{code}m{s}\x1b[0m")
        } else {
            s.to_string()
        }
    }
    fn bold(&self, s: &str) -> String {
        self.style("1", s)
    }
    fn dim(&self, s: &str) -> String {
        self.style("2", s)
    }
}

fn str_field<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("?")
}

pub fn link_summary(l: &Link) -> String {
    let r = &l.reference;
    let s = match l.kind.as_str() {
        "slack" => {
            let thread = if r.get("thread_ts").is_some() {
                " (thread)"
            } else {
                ""
            };
            format!(
                "slack {}#{}{thread}",
                str_field(r, "workspace"),
                str_field(r, "channel")
            )
        }
        "jira" => format!("jira {}", str_field(r, "key")),
        "github_pr" => format!(
            "pr {}/{}#{}",
            str_field(r, "owner"),
            str_field(r, "repo"),
            r.get("number").and_then(Value::as_u64).unwrap_or(0)
        ),
        "sentry" => format!(
            "sentry {} {} {}",
            str_field(r, "org"),
            str_field(r, "resource"),
            str_field(r, "id")
        ),
        _ => l.url.clone(),
    };
    match &l.label {
        Some(label) => format!("{s} \"{label}\""),
        None => s,
    }
}

fn print_board(out: &Out, data: &BoardWithItems, only_nonempty: bool) {
    for c in &data.board.columns {
        let items: Vec<&Item> = data.items.iter().filter(|i| i.status == c.key).collect();
        if only_nonempty && items.is_empty() {
            continue;
        }
        let wip = c.wip_limit.map(|w| format!("/{w}")).unwrap_or_default();
        println!(
            "{}",
            out.bold(&format!("{} ({}{wip})", c.name, items.len()))
        );
        for i in items {
            let kinds: Vec<&str> = i.links.iter().map(|l| l.kind.as_str()).collect();
            let links = if kinds.is_empty() {
                String::new()
            } else {
                out.dim(&format!("  [{}]", kinds.join(" ")))
            };
            let archived = if i.archived {
                out.dim(" (archived)")
            } else {
                String::new()
            };
            println!("  #{:<4} {}{archived}{links}", i.id, i.title);
            if let Some(line) = i.note.lines().find(|l| !l.trim().is_empty()) {
                println!("         {}", out.dim(line.trim()));
            }
        }
    }
}

fn print_item(out: &Out, s: &Store, item: &Item) -> Result<()> {
    let board = s
        .list_boards(true)?
        .into_iter()
        .find(|b| b.id == item.board_id)
        .context("board missing")?;
    let status = board
        .columns
        .iter()
        .find(|c| c.key == item.status)
        .map_or(item.status.as_str(), |c| c.name.as_str());
    println!("{}", out.bold(&format!("#{} {}", item.id, item.title)));
    println!(
        "{}",
        out.dim(&format!(
            "{} · {status}{} · rev {} · updated {} by {}",
            board.slug,
            if item.archived { " (archived)" } else { "" },
            item.rev,
            item.updated_at,
            item.updated_by
        ))
    );
    if !item.note.trim().is_empty() {
        println!("\n{}", out.bold("Note"));
        for l in item.note.lines() {
            println!("  {l}");
        }
    }
    if !item.description.trim().is_empty() {
        println!("\n{}", out.bold("Description"));
        for l in item.description.lines() {
            println!("  {l}");
        }
    }
    if !item.links.is_empty() {
        println!("\n{}", out.bold("Links"));
        for l in &item.links {
            println!("  [{}] {}  {}", l.id, link_summary(l), out.dim(&l.url));
        }
    }
    Ok(())
}

fn short(v: &Value) -> String {
    match v {
        Value::Null => "∅".into(),
        Value::String(s) if s.is_empty() => "''".into(),
        Value::String(s) if s.len() <= 60 && !s.contains('\n') => format!("'{s}'"),
        Value::String(s) => format!("({} chars)", s.chars().count()),
        Value::Array(a) => {
            let keys: Vec<&str> = a.iter().map(|c| str_field(c, "key")).collect();
            format!("[{}]", keys.join(","))
        }
        other => other.to_string(),
    }
}

fn print_history_entry(out: &Out, e: &HistoryEntry) {
    let head = |at: &str, actor: &str| out.dim(&format!("{} {actor:<12}", &at[..at.len().min(19)]));
    match e {
        HistoryEntry::Item {
            at,
            actor,
            rev,
            changes,
            ..
        }
        | HistoryEntry::Board {
            at,
            actor,
            rev,
            changes,
            ..
        } => {
            let parts: Vec<String> = changes
                .iter()
                .map(|c| {
                    if c.from.is_null() {
                        format!("{}={}", c.field, short(&c.to))
                    } else {
                        format!("{}: {} → {}", c.field, short(&c.from), short(&c.to))
                    }
                })
                .collect();
            println!("{} rev {rev:<3} {}", head(at, actor), parts.join("; "));
        }
        HistoryEntry::Link {
            at,
            actor,
            action,
            link,
            ..
        } => {
            let sign = match *action {
                "added" => "+",
                "removed" => "-",
                _ => "~",
            };
            println!(
                "{} {sign} link [{}] {}",
                head(at, actor),
                link.id,
                link_summary(link)
            );
        }
    }
}
