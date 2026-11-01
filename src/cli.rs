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
  title        Short name of the work.
  description  Context for the work: goal, scope, acceptance criteria, pointers (markdown).
  status       The column the item is in. Hidden columns (e.g. Archived) are left out of
               the board and `brd ls` unless shown (`brd ls --all`).
  note         The current state: progress, blocker, next step (markdown).
  links        Slack messages, Jira issues, GitHub PRs, Sentry issues/alerts, other URLs.
  deleted      Removed from the board and lists (`brd rm`); kept in history and restorable
               with `brd restore`. Listed by `brd ls --deleted`.

History: every edit, including a delete, is stored as a new revision; nothing is overwritten.
`brd log <id>` lists each field change with its time and actor ($BRD_ACTOR).";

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
        /// Short name of the work
        title: String,
        /// Column key or name [default: first column]
        #[arg(short, long)]
        status: Option<String>,
        /// Context: goal, scope, acceptance criteria (markdown)
        #[arg(short, long = "desc")]
        description: Option<String>,
        /// Current state: progress, blocker, next step
        #[arg(short, long)]
        note: Option<String>,
        /// Link URL (Slack, Jira, GitHub PR, Sentry, any URL); repeatable
        #[arg(short, long = "link")]
        links: Vec<String>,
    },
    /// List items grouped by column
    Ls {
        /// Only this column (key or name; hidden columns too)
        #[arg(short, long)]
        status: Option<String>,
        /// Include hidden columns
        #[arg(short, long)]
        all: bool,
        /// Include deleted items
        #[arg(long)]
        deleted: bool,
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
    /// Edit title, description or note (previous values stay in `brd log`)
    #[command(after_help = FIELDS_HELP)]
    Edit {
        #[arg(value_parser = item_id)]
        id: i64,
        /// Short name of the work
        #[arg(long)]
        title: Option<String>,
        /// Context: goal, scope, acceptance criteria (markdown)
        #[arg(short, long = "desc", conflicts_with = "edit")]
        description: Option<String>,
        /// Edit the description in $EDITOR
        #[arg(short, long)]
        edit: bool,
        /// Current state: progress, blocker, next step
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
    /// Set an item's note (current state; previous notes stay in `brd log`)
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
    /// List Slack channels in use, or name one (links carry only the channel ID)
    Channel {
        /// Channel ID, e.g. C0123ABCDEF
        #[arg(requires = "name")]
        id: Option<String>,
        /// Display name, e.g. alerts_storefront_production ("" forgets it)
        name: Option<String>,
    },
    /// Delete an item (soft: kept in history; `brd restore` undoes it)
    Rm {
        #[arg(value_parser = item_id)]
        id: i64,
    },
    /// Restore a deleted item
    Restore {
        #[arg(value_parser = item_id)]
        id: i64,
    },
    /// Show an item's history: every field change with its time and actor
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
        /// Columns as "key:Name,key2:Name 2"; a ":hidden" suffix hides a column from the board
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
    /// Replace the column config ("key:Name[:hidden],..."); colors/WIP limits of kept keys are preserved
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
                    links: links.iter().map(|l| crate::resolve::upgrade(l)).collect(),
                },
            )?;
            println!("Created #{} in {slug}/{}", item.id, item.status);
        }
        Cmd::Ls {
            status,
            all,
            deleted,
            json,
        } => {
            let slug = resolve_board(s, cli.board)?;
            let mut data = s.board_with_items(&slug, deleted)?;
            if let Some(st) = &status {
                let key = data
                    .board
                    .columns
                    .iter()
                    .find(|c| &c.key == st || c.name.eq_ignore_ascii_case(st))
                    .map(|c| c.key.clone())
                    .or_else(|| {
                        // a removed column's key, still held by deleted items
                        data.items
                            .iter()
                            .any(|i| &i.status == st)
                            .then(|| st.clone())
                    })
                    .with_context(|| format!("unknown status '{st}'"))?;
                data.items.retain(|i| i.status == key);
            } else if !all {
                let hidden: Vec<String> = (data.board.columns.iter())
                    .filter(|c| c.hidden)
                    .map(|c| c.key.clone())
                    .collect();
                data.board.columns.retain(|c| !c.hidden);
                data.items.retain(|i| !hidden.contains(&i.status));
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
            let link = s.add_link(id, &crate::resolve::upgrade(&url), label)?;
            println!("Linked #{id}: [{}] {}", link.id, link_summary(&link));
        }
        Cmd::Channel { id: Some(id), name } => {
            let name = name.unwrap_or_default();
            s.set_slack_channel(&id, &name)?;
            match name.trim().trim_start_matches('#').trim() {
                "" => println!("Forgot the name of {}", id.trim()),
                n => println!("{} is #{n}", id.trim()),
            }
        }
        Cmd::Channel { id: None, .. } => {
            for c in s.slack_channels()? {
                let name = c
                    .name
                    .map_or_else(|| out.dim("(unnamed)"), |n| format!("#{n}"));
                println!(
                    "{:<12} {name}  {}",
                    c.channel,
                    out.dim(&format!("({} links)", c.links))
                );
            }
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
        Cmd::Rm { id } => set_deleted(s, id, true)?,
        Cmd::Restore { id } => set_deleted(s, id, false)?,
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

fn set_deleted(s: &mut Store, id: i64, deleted: bool) -> Result<()> {
    let item = s.patch_item(
        id,
        ItemPatch {
            deleted: Some(deleted),
            ..Default::default()
        },
    )?;
    if item.deleted {
        println!("#{} deleted (undo: brd restore {})", item.id, item.id);
    } else {
        println!("#{} restored", item.id);
    }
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
                let hidden = if c.hidden { " (hidden)" } else { "" };
                println!("  {:<12} {:<20} {n}{wip}{hidden}", c.key, c.name);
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
    hyperlinks: bool,
}

impl Out {
    fn new() -> Self {
        let tty = std::io::stdout().is_terminal();
        Self {
            color: tty && std::env::var_os("NO_COLOR").is_none(),
            hyperlinks: tty,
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
    /// OSC 8 terminal hyperlink; plain text when not a terminal.
    fn link(&self, url: &str, text: &str) -> String {
        if self.hyperlinks && !url.chars().any(char::is_control) {
            format!("\x1b]8;;{url}\x1b\\{text}\x1b]8;;\x1b\\")
        } else {
            text.to_string()
        }
    }
}

fn str_field<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("?")
}

/// Short chip text, as on web board cards (`linkShort` in web/src/format.ts).
fn link_short(l: &Link) -> String {
    let r = &l.reference;
    match l.kind.as_str() {
        "jira" => str_field(r, "key").to_string(),
        "github_pr" => format!(
            "{}#{}",
            str_field(r, "repo"),
            r.get("number").and_then(Value::as_u64).unwrap_or(0)
        ),
        // A numeric id is opaque: name the resource instead (short IDs read fine).
        "sentry" => {
            let id = str_field(r, "id");
            if id.bytes().all(|b| b.is_ascii_digit()) {
                str_field(r, "resource").to_string()
            } else {
                id.to_string()
            }
        }
        "slack" => match &l.channel_name {
            Some(name) => format!("#{name}"),
            None if r.get("thread_ts").is_some() => "thread".into(),
            None => "msg".into(),
        },
        _ => url::Url::parse(&l.url)
            .ok()
            .and_then(|u| {
                u.host_str()
                    .map(|h| h.strip_prefix("www.").unwrap_or(h).to_string())
            })
            .unwrap_or_else(|| "link".into()),
    }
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
            match &l.channel_name {
                Some(name) => format!("slack #{name}{thread}"),
                None => format!(
                    "slack {}#{}{thread}",
                    str_field(r, "workspace"),
                    str_field(r, "channel")
                ),
            }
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
    // (status key, heading, wip suffix): the board's columns, then any statuses left behind
    // by removed columns (only deleted items can have one).
    let mut groups: Vec<(&str, String, String)> = data
        .board
        .columns
        .iter()
        .map(|c| {
            let wip = c.wip_limit.map(|w| format!("/{w}")).unwrap_or_default();
            (c.key.as_str(), c.name.clone(), wip)
        })
        .collect();
    for i in &data.items {
        if !groups.iter().any(|(k, ..)| *k == i.status) {
            let heading = format!("{} (removed column)", i.status);
            groups.push((&i.status, heading, String::new()));
        }
    }
    for (key, heading, wip) in groups {
        let items: Vec<&Item> = data.items.iter().filter(|i| i.status == key).collect();
        if only_nonempty && items.is_empty() {
            continue;
        }
        println!("{}", out.bold(&format!("{heading} ({}{wip})", items.len())));
        for i in items {
            let links: String = i
                .links
                .iter()
                .map(|l| format!("  {}", out.dim(&out.link(&l.url, &link_short(l)))))
                .collect();
            let deleted = if i.deleted {
                out.dim(" (deleted)")
            } else {
                String::new()
            };
            println!("  #{:<4} {}{deleted}{links}", i.id, i.title);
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
            if item.deleted { " (deleted)" } else { "" },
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
