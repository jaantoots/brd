//! Command-line interface. Works on the SQLite store directly; no server needed.

use std::io::IsTerminal;
use std::os::unix::process::parent_id;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use serde_json::Value;

use crate::sources::jira::Jira;
use crate::sources::{docs, sentry};
use crate::store::{self, Store};
use crate::{events, herdr, judge, ops, server, sync};
use brd_model::*;

/// How often a session that watches says that it is still there.
const BEAT: Duration = Duration::from_secs(300);

#[derive(Parser)]
#[command(name = "brd", version, about = "Work across docs, Jira and GitHub, in one list", after_help = HELP)]
pub struct Cli {
    /// SQLite database path [default: $XDG_DATA_HOME/brd/brd.db]
    #[arg(long, env = "BRD_DB", global = true)]
    db: Option<PathBuf>,
    /// Board slug [default: nearest .brd file, else the only board]
    #[arg(short, long, env = "BRD_BOARD", global = true)]
    board: Option<String>,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

const HELP: &str = "\
<REF> is an item's number (86), a ticket key (PA-1068), a PR (storefront#1177), a doc's name, a Sentry
id, or `.` for the item the current git branch belongs to.

State is derived from docs, Jira, GitHub and Sentry; there is no status to set on a local item.
Say who is on it (`claim`), what you need decided (`ask`), who it waits on (`hold`), that it
happened again (`seen`), and how it ended (`close`). `set`, `comment`, `ticket` and `push` write to
Jira. $BRD_ACTOR names an agent.";

#[derive(Subcommand)]
enum Cmd {
    /// List items by status, the last changed first (the default command); epics are only counted
    Ls {
        /// Words to match, or status:review, is:ci-failing, who:ana
        filter: Vec<String>,
        /// Include closed items, ideas, epics and what is hidden
        #[arg(short, long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// Show one item: its facts, PRs, drift, questions and occurrences
    Show {
        reference: String,
        #[arg(long)]
        json: bool,
    },
    /// What an agent session should know: this branch's item, your claims, answers, what is open
    Brief,
    /// Show what happened to an item, here and at its sources
    Log {
        reference: String,
        #[arg(long)]
        json: bool,
    },
    /// Open an item's ticket, doc or PR in the browser
    Open { reference: String },
    /// Review a PR's code in the browser; `brd serve` has to be running
    Review {
        /// Its address, repo#n, an item, or `.` for the current branch's
        #[arg(default_value = ".")]
        reference: String,
        #[arg(long, default_value_t = 7777)]
        port: u16,
    },
    /// Have an independent reviewer judge whether an item is ready to be put up for approval. Takes minutes, and
    /// is kept: `brd show` has the last verdict. Without an item, list every run and what it cost
    Judge {
        reference: Option<String>,
        /// codex or claude
        #[arg(long, default_value = "codex", requires = "reference")]
        with: Reviewer,
        /// With no item
        #[arg(long, conflicts_with = "reference")]
        json: bool,
    },
    /// Add a local item: work with no ticket or doc
    Add {
        /// The problem or the ask, in a few words
        title: String,
        /// What happens, in at most 280 characters
        #[arg(long)]
        brief: Option<String>,
        /// Slack, Jira, GitHub PR, Sentry or any other URL; repeatable
        #[arg(short, long = "link")]
        links: Vec<String>,
    },
    /// Change a local item's title or brief
    Edit {
        reference: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        brief: Option<String>,
    },
    /// Link a Slack message, Jira issue, GitHub PR, Sentry issue or URL
    Link {
        reference: String,
        url: String,
        #[arg(long)]
        label: Option<String>,
    },
    /// Remove a link, by the id `brd show` gives
    Unlink { link: i64 },
    /// Say this session is working on an item
    Claim {
        reference: String,
        /// Take it over from another live session
        #[arg(long)]
        take: bool,
    },
    /// Stop working on an item
    Release { reference: String },
    /// Put a question to the user about an item this session has claimed, which is how the answer reaches it
    Ask {
        reference: String,
        question: String,
        /// An answer to choose from; repeatable
        #[arg(short, long = "option")]
        options: Vec<String>,
        /// What you do meanwhile: an option, or its number
        #[arg(long)]
        default: Option<String>,
    },
    /// Answer a question, in words or by an option's number; also to record what was settled elsewhere
    Answer { ask: i64, answer: String },
    /// Say something to the agent on an item, or to the next one to claim it
    Tell { reference: String, text: String },
    /// Print what happens on the items this session claims, as it happens. The Claude Code plugin runs it
    Watch {
        /// The plugin's hook, for Claude's desktop app: exit with 2 once something has, which wakes the session
        #[arg(long, hide = true)]
        hook: bool,
    },
    /// Record that it happened again
    Seen {
        reference: String,
        #[arg(default_value = "")]
        text: String,
        /// RFC 3339 [default: now]
        #[arg(long)]
        at: Option<String>,
        /// Region, workspace or service
        #[arg(long = "where")]
        place: Option<String>,
    },
    /// Wait on someone, until a date, or both
    Hold {
        reference: String,
        who: Option<String>,
        /// YYYY-MM-DD; from then on it says that the wait is over
        #[arg(long)]
        until: Option<String>,
    },
    /// Stop waiting
    Resume { reference: String },
    /// Close a local item: fixed, recorded, answered, handed_off, no_action or wont_do
    Close {
        reference: String,
        outcome: String,
        /// recorded: the Jira key or URL. fixed: the PR. handed_off: who took it
        to: Option<String>,
    },
    /// Open a closed local item again
    Reopen { reference: String },
    /// Put an item out of sight until it closes; only when the user decides so
    Hide { reference: String },
    /// Bring a hidden item back
    Unhide { reference: String },
    /// Delete a local item (kept in history)
    Rm { reference: String },
    /// Bring a deleted item back
    Restore { number: String },
    /// Write a field to Jira: status, priority or assignee
    Set {
        reference: String,
        field: String,
        /// A status, a priority, or a name ("me", "none")
        value: String,
    },
    /// Comment on the ticket (markdown)
    Comment { reference: String, text: String },
    /// Mark an item's PRs as ready for approval, or one PR (`repo#n`), as its repo says it: by a label or by
    /// leaving draft; only when the user decides so
    Ready {
        reference: String,
        /// No longer ready
        #[arg(long)]
        off: bool,
    },
    /// Put an item's PRs in draft, or one PR (`repo#n`), or take them out
    Draft {
        reference: String,
        /// Take them out of draft
        #[arg(long)]
        off: bool,
    },
    /// Create the Jira ticket an item lacks, from its doc or brief
    Ticket {
        reference: String,
        /// The epic it belongs to
        #[arg(long)]
        epic: Option<String>,
    },
    /// Compare the ticket with what its doc and PRs say it should be
    Diff { reference: String },
    /// Settle what `drift` reports: write the ticket fields that disagree
    Push {
        /// [default: every item on the board that disagrees]
        references: Vec<String>,
        /// Write the description from the doc, also where no check asks for it
        #[arg(long)]
        description: bool,
        /// Replace a description edited in Jira
        #[arg(long)]
        force: bool,
        #[arg(short = 'n', long)]
        dry_run: bool,
    },
    /// List disagreements between docs, tickets and PRs; exit 1 when there are any
    Drift,
    /// Read the sources now
    Sync,
    /// List Slack channels in use, or name one (links carry only the channel ID)
    Channel {
        #[arg(requires = "name")]
        id: Option<String>,
        /// Display name ("" forgets it)
        name: Option<String>,
    },
    /// Manage boards
    #[command(subcommand)]
    Board(BoardCmd),
    /// Run the web UI + HTTP API on 127.0.0.1
    Serve {
        #[arg(long, default_value_t = 7777)]
        port: u16,
        /// Open the UI in a browser
        #[arg(long)]
        open: bool,
        /// Don't read sources or send writes
        #[arg(long)]
        offline: bool,
    },
    /// The Claude Code plugin's `SessionStart` hook
    #[command(hide = true)]
    SessionStart,
    #[command(hide = true)]
    Mv { _args: Vec<String> },
    #[command(hide = true)]
    Note { _args: Vec<String> },
}

#[derive(Subcommand)]
enum BoardCmd {
    /// Create a board
    New {
        slug: String,
        #[arg(long)]
        name: Option<String>,
    },
    /// List boards, with what is open on each
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// Show where a board's items come from, or set it from JSON on stdin
    Sources {
        slug: String,
        /// Read the new sources from stdin
        #[arg(long)]
        set: bool,
    },
    Rename {
        slug: String,
        name: String,
    },
    /// Hide a board
    Archive {
        slug: String,
    },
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

fn env(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.trim().is_empty())
}

/// A working directory as people name it: its last component.
fn place() -> String {
    std::env::current_dir()
        .ok()
        .and_then(|d| Some(d.file_name()?.to_string_lossy().into_owned()))
        .unwrap_or_default()
}

struct App {
    store: Mutex<Store>,
    board: Option<String>,
    out: Out,
    /// Tells apart sessions of one agent.
    session: String,
}

fn browse(url: &str) -> Result<()> {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    Command::new(opener).arg(url).status()?;
    Ok(())
}

pub fn run(cli: Cli) -> Result<()> {
    let db = db_path(cli.db)?;
    if let Some(Cmd::Serve {
        port,
        open,
        offline,
    }) = cli.cmd
    {
        let store = Store::open(&db, "web")?;
        return tokio::runtime::Runtime::new()?.block_on(server::serve(store, port, open, offline));
    }
    // Codex first: one that Claude Code started has both.
    let codex = env("CODEX_THREAD_ID").map(|t| format!("{}{t}", events::CODEX));
    let claude = env("CLAUDE_CODE_SESSION_ID");
    let agent = match (&codex, &claude) {
        (Some(_), _) => "codex",
        (_, Some(_)) => "claude",
        _ => "cli",
    };
    let actor = env("BRD_ACTOR").unwrap_or_else(|| agent.into());
    // The agent's own id is what reaches it, so that goes before one made up for it.
    let session = codex
        .or(claude)
        .or_else(|| env("BRD_SESSION"))
        .unwrap_or_else(|| format!("{actor}@{}", place()));
    let mut store = Store::open(&db, actor)?;
    store.beat(&session)?;
    App {
        store: Mutex::new(store),
        board: cli.board,
        out: Out::new(),
        session,
    }
    .run(cli.cmd.unwrap_or(Cmd::Ls {
        filter: vec![],
        all: false,
        json: false,
    }))
}

impl App {
    fn s(&self) -> std::sync::MutexGuard<'_, Store> {
        self.store.lock().expect("store lock")
    }

    /// The PR someone means: any by its name, else that of a branch or an item.
    fn pr(&self, reference: &str) -> Result<PrId> {
        if reference == "." {
            let out = Command::new("gh")
                .args(["pr", "view", "--json", "url", "--jq", ".url"])
                .output()
                .context("cannot run gh")?;
            let url = String::from_utf8_lossy(&out.stdout);
            return PrId::parse(&url, None).context("this branch has no PR");
        }
        // Of the board chosen, else of any.
        let here = self.slug().ok();
        let mut boards = self.s().list_boards(false)?;
        boards.sort_by_key(|b| here.as_ref() != Some(&b.slug));
        let org = boards.into_iter().find_map(|b| Some(b.sources.github?.org));
        if let Some(pr) = PrId::parse(reference, org.as_deref()) {
            return Ok(pr);
        }
        let id = self.item(reference)?;
        let row = self.s().row(id)?;
        let live = row.prs.iter().find(|p| p.pr.state.live());
        (live.or(row.prs.first()).map(|p| p.pr.id()))
            .with_context(|| format!("{} has no PR", row.name()))
    }

    fn slug(&self) -> Result<String> {
        resolve_board(&self.s(), self.board.clone())
    }

    /// The one item a reference means: on the current board if it is there, else on any.
    fn item(&self, reference: &str) -> Result<i64> {
        let r = if reference == "." {
            branch().context("`.` needs a git branch")?
        } else {
            reference.to_string()
        };
        let board = self.slug().ok().and_then(|b| self.s().board(&b).ok());
        let mut hits = self.s().find(board.as_ref(), &r)?;
        if hits.is_empty() && board.is_some() {
            hits = self.s().find(None, &r)?;
        }
        match hits.as_slice() {
            [one] => Ok(*one),
            [] => bail!("nothing matches '{r}'"),
            many => {
                let ids = many
                    .iter()
                    .map(|i| self.name(*i))
                    .collect::<Result<Vec<_>>>()?;
                bail!("'{r}' could be {}", ids.join(" or "))
            }
        }
    }

    fn name(&self, id: i64) -> Result<String> {
        Ok(self.s().row(id)?.name())
    }

    fn patch(&self, id: i64, p: ItemPatch) -> Result<()> {
        self.s().patch_item(id, p)?;
        Ok(())
    }

    /// An item, and which of its PRs `reference` names: none when it is the item itself.
    fn prs(&self, reference: &str) -> Result<(i64, Vec<String>)> {
        let id = self.item(reference)?;
        let row = self.s().row(id)?;
        // A PR's name means that PR, never the rest of its item.
        let reference = reference.trim();
        let branch = |p: &&RowPr| p.pr.state.live() && p.pr.head == reference;
        let prs = match reference.split_once('#') {
            Some((repo, n)) if !repo.is_empty() => {
                let named = |p: &&RowPr| {
                    let id = p.pr.id();
                    let full = format!("{}/{}", id.owner, id.repo);
                    n == id.number.to_string()
                        && [&id.repo, &full]
                            .iter()
                            .any(|r| r.eq_ignore_ascii_case(repo))
                };
                let found: Vec<&RowPr> = row.prs.iter().filter(named).collect();
                let [p] = found[..] else {
                    bail!("{} has {} PRs named {reference}", row.name(), found.len());
                };
                vec![p.pr.id().key()]
            }
            // So does its branch's.
            _ => (row.prs.iter().filter(branch))
                .map(|p| p.pr.id().key())
                .collect(),
        };
        Ok((id, prs))
    }

    /// Send what was just queued, and say how each went.
    fn send(&self, queued: Vec<Op>) -> Result<()> {
        ops::run_queued(&self.store)?;
        let mut failed = 0;
        for q in &queued {
            let op = self.s().op(q.id)?;
            let name = self.name(op.item_id)?;
            let text = match &op.write {
                Write::Comment(_) => "commented".into(),
                Write::Description(_) => "description written".into(),
                Write::Create(_) => format!("created {name}"),
                Write::Label(_) | Write::Draft(_) => {
                    let pr = self.s().pr(op.target.as_deref().unwrap_or_default())?;
                    let pr = pr.map_or(String::new(), |p| p.id().short());
                    match &op.write {
                        Write::Label(l) if l.on => format!("{pr} labelled {}", l.name),
                        Write::Label(l) => format!("{pr} no longer {}", l.name),
                        w => format!("{pr} {}", w.text()),
                    }
                }
                w => format!("{} → {}", w.field(), w.text()),
            };
            match op.state {
                OpState::Failed => {
                    failed += 1;
                    let why = op.error.unwrap_or_default();
                    eprintln!("{name}: {} failed. {why}", op.write.field());
                }
                OpState::Dropped => {
                    println!("{name}: a later {} replaced this one", op.write.field())
                }
                _ => println!("{name}: {text}"),
            }
        }
        if failed > 0 {
            bail!("{failed} of {} writes failed", queued.len());
        }
        Ok(())
    }

    fn write(&self, id: i64, w: Write) -> Result<()> {
        let op = self.s().enqueue(id, w)?;
        match op {
            Some(op) => self.send(vec![op]),
            None => {
                println!("{}: already so", self.name(id)?);
                Ok(())
            }
        }
    }

    /// Runs for as long as its session's process, and keeps the session's claims live.
    fn watch(&self) -> Result<()> {
        let pid = parent_id();
        let (mut seen, mut beat) = (None, std::time::Instant::now());
        // Whoever started it is gone, however that ended.
        while parent_id() != 1 {
            if let Err(e) = self.tell_new(pid, &mut seen, &mut beat) {
                eprintln!("brd: {e}");
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        Ok(())
    }

    /// Claude's desktop app starts no monitors, so there a hook watches from the end of each turn, for as long as
    /// the session has claims. Its exit code wakes the session with what it printed.
    fn watch_in_desktop(&self) -> Result<()> {
        if env("CLAUDE_CODE_ENTRYPOINT").is_none_or(|e| e != "claude-desktop") {
            return Ok(());
        }
        let pid = parent_id();
        // The one from an earlier turn may still be waiting.
        let lock = std::fs::File::create(std::env::temp_dir().join(format!("brd-watch-{pid}")))?;
        if lock.try_lock().is_err() {
            return Ok(());
        }
        let (mut seen, mut beat) = (None, std::time::Instant::now());
        while pid != 1 && parent_id() == pid {
            let session = self.session_of(pid)?;
            if self.s().session_claims(&session)?.is_empty() {
                break;
            }
            match self.tell_new(pid, &mut seen, &mut beat) {
                Ok(true) => std::process::exit(2),
                Ok(false) => {}
                Err(e) => eprintln!("brd: {e}"),
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        Ok(())
    }

    /// The session that a process is in now, which `/clear` changes.
    fn session_of(&self, pid: u32) -> Result<String> {
        let session = self.s().session_in(pid)?;
        Ok(session.unwrap_or_else(|| self.session.clone()))
    }

    /// Tell the session what it hasn't been told, and give whether there was anything. What you did is typed
    /// into its pane where that can be, as Claude Code says of all that is printed that it isn't from you.
    fn tell_new(
        &self,
        pid: u32,
        seen: &mut Option<i64>,
        beat: &mut std::time::Instant,
    ) -> Result<bool> {
        let due = beat.elapsed() > BEAT;
        let now = self.s().pulse()?;
        if *seen == Some(now) && !due {
            return Ok(false);
        }
        let session = self.session_of(pid)?;
        if due {
            self.s().beat(&session)?;
            *beat = std::time::Instant::now();
        }
        let all = self.s().untold(Some(&session))?;
        if !all.is_empty() {
            let (yours, mut print): (Vec<_>, Vec<_>) =
                (all.iter().map(|(_, e)| e)).partition(|e| store::is_you(&e.actor));
            let typed = |all| herdr::type_to(&session, &events::message(all));
            if !yours.is_empty() && typed(&yours).is_err() {
                print = all.iter().map(|(_, e)| e).collect();
            }
            for e in print {
                println!("{}", events::line(e));
            }
            let ids: Vec<i64> = all.iter().map(|(_, e)| e.id).collect();
            self.s().told(&ids, &session)?;
        }
        *seen = Some(now);
        Ok(!all.is_empty())
    }

    fn run(&self, cmd: Cmd) -> Result<()> {
        let out = &self.out;
        match cmd {
            Cmd::Serve { .. } => unreachable!("handled before the store opens"),
            Cmd::Mv { .. } => bail!(
                "items have no columns: their state is derived. Use `brd claim`, `brd hold <ref> <who>` \
                 or `brd close <ref> <outcome>`"
            ),
            Cmd::Note { .. } => bail!(
                "items have no note: link the PR or ticket and their state shows. Use `brd hold <ref> <who>` \
                 for who it waits on, `brd close <ref> <outcome>` for how it ended, `brd ask` for a decision"
            ),
            Cmd::Ls { filter, all, json } => {
                let slug = self.slug()?;
                let view = self.s().view(&slug, all)?;
                let f = Filter::parse(&filter.join(" "));
                let rows: Vec<&Row> = (view.rows.iter()).filter(|r| f.matches(r)).collect();
                if json {
                    return print_json(&rows);
                }
                out.list(&rows, all || !f.is_empty());
                for s in view.sync.iter().filter(|s| s.error.is_some()) {
                    eprintln!("{}: {}", s.source, s.error.as_deref().unwrap_or_default());
                }
            }
            Cmd::Show { reference, json } => {
                let id = self.item(&reference)?;
                let d = self.s().detail(id)?;
                if json {
                    return print_json(&d);
                }
                out.item(&d);
            }
            Cmd::Brief => self.brief(&self.session)?,
            Cmd::Log { reference, json } => {
                let id = self.item(&reference)?;
                let d = self.s().detail(id)?;
                if json {
                    return print_json(&d.activity);
                }
                for a in d.activity.iter().rev() {
                    out.activity(a);
                }
            }
            Cmd::Open { reference } => {
                let id = self.item(&reference)?;
                let row = self.s().row(id)?;
                let url = (row.url.clone())
                    .or_else(|| row.links.first().map(|l| l.url.clone()))
                    .with_context(|| format!("{} has nothing to open", row.name()))?;
                browse(&url)?;
            }
            Cmd::Review { reference, port } => {
                let pr = self.pr(&reference)?;
                let at = std::net::SocketAddr::from(([127, 0, 0, 1], port));
                std::net::TcpStream::connect_timeout(&at, Duration::from_secs(1))
                    .with_context(|| format!("`brd serve` isn't running on port {port}"))?;
                let (owner, repo) = (pr.owner, pr.repo);
                browse(&format!("http://{at}/pr/{owner}/{repo}/{}", pr.number))?;
            }
            Cmd::Judge {
                reference: Some(reference),
                with,
                ..
            } => {
                let id = self.item(&reference)?;
                let run = judge::start(&mut self.s(), id, with, Some(&self.session))?;
                judge::finish(&self.store, &run, |says| eprintln!("{says}\n"))?;
                let all = self.s().judgings(None)?;
                let j = all.iter().find(|j| j.id == run.id).context("it is gone")?;
                if j.state == Judged::Failed {
                    bail!("no verdict: {}", j.text);
                }
                println!("{}", j.text);
                eprintln!("\n{}", out.dim(&judging(j)));
            }
            Cmd::Judge { json, .. } => {
                let all = self.s().judgings(None)?;
                if json {
                    return print_json(&all);
                }
                for j in &all {
                    println!("{:<9} {}", self.name(j.item_id)?, judging(j));
                }
                // A sum of nothing is -0.
                let cost = all.iter().filter_map(|j| j.cost).fold(0.0, |a, b| a + b);
                let n = all.len();
                let s = if n == 1 { "" } else { "s" };
                println!(
                    "{}",
                    out.dim(&format!("{n} run{s}, ${cost:.2} at API prices"))
                );
            }
            Cmd::Add {
                title,
                brief,
                links,
            } => {
                let slug = self.slug()?;
                let links = links.iter().map(|l| sentry::upgrade(l)).collect();
                let item = self.s().create_item(
                    &slug,
                    NewItem {
                        title,
                        brief,
                        links,
                    },
                )?;
                println!("{} added to {slug}", self.name(item.id)?);
            }
            Cmd::Edit {
                reference,
                title,
                brief,
            } => {
                let id = self.item(&reference)?;
                self.patch(
                    id,
                    ItemPatch {
                        title,
                        brief,
                        ..Default::default()
                    },
                )?;
                println!("{} edited", self.name(id)?);
            }
            Cmd::Link {
                reference,
                url,
                label,
            } => {
                let id = self.item(&reference)?;
                let url = self.as_url(&url)?;
                let l = self.s().add_link(id, &url, label)?;
                println!("{} links [{}] {}", self.name(id)?, l.id, l.text());
            }
            Cmd::Unlink { link } => {
                let l = self.s().remove_link(link)?;
                println!("{} no longer links {}", self.name(l.item_id)?, l.text());
            }
            Cmd::Claim { reference, take } => {
                let id = self.item(&reference)?;
                let c = self.s().claim(id, &self.session, &place(), take)?;
                println!(
                    "{} is claimed by {} in {}",
                    self.name(id)?,
                    c.actor,
                    c.place
                );
            }
            Cmd::Release { reference } => {
                let id = self.item(&reference)?;
                self.s().release(id)?;
                println!("{} is released", self.name(id)?);
            }
            Cmd::Ask {
                reference,
                question,
                options,
                default,
            } => {
                let id = self.item(&reference)?;
                let a = self.s().ask(
                    id,
                    &self.session,
                    NewAsk {
                        question,
                        options,
                        default,
                    },
                )?;
                println!("ask {} on {}", a.id, self.name(id)?);
            }
            Cmd::Answer { ask, answer } => {
                let a = self.s().answer(ask, &answer)?;
                println!("ask {ask}: {}", a.answer.unwrap_or_default());
            }
            Cmd::Tell { reference, text } => {
                let id = self.item(&reference)?;
                self.s().say(id, &text)?;
                let row = self.s().row(id)?;
                let to = row.claim.as_ref().map(|c| c.actor.clone());
                let to = to.unwrap_or_else(|| "the next agent to claim it".into());
                println!("{}: for {to}", row.name());
            }
            Cmd::Watch { hook: false } => self.watch()?,
            Cmd::Watch { hook: true } => self.watch_in_desktop()?,
            Cmd::SessionStart => {
                let text = std::io::read_to_string(std::io::stdin())?;
                let start: Value = serde_json::from_str(&text).context("the hook's input")?;
                let id = start["session_id"].as_str().context("no session_id")?;
                let cleared = start["source"] == "clear";
                self.s().enter(parent_id(), id, cleared)?;
                // Not every directory has a board, which is nothing to tell.
                let _ = self.brief(id);
            }
            Cmd::Seen {
                reference,
                text,
                at,
                place,
            } => {
                let id = self.item(&reference)?;
                let at = at
                    .map(|a| {
                        chrono::DateTime::parse_from_rfc3339(&a)
                            .map(|d| d.to_utc())
                            .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
                            .with_context(|| format!("'{a}' is not like 2026-12-18T14:11:00Z"))
                    })
                    .transpose()?;
                self.s()
                    .add_occurrence(id, Occurrence { at, place, text })?;
                println!("{} seen again", self.name(id)?);
            }
            Cmd::Hold {
                reference,
                who,
                until,
            } => {
                let id = self.item(&reference)?;
                let waiting = Some(Some(Waiting { on: who, until }));
                self.patch(
                    id,
                    ItemPatch {
                        waiting,
                        ..Default::default()
                    },
                )?;
                println!("{} waits", self.name(id)?);
            }
            Cmd::Resume { reference } => {
                let id = self.item(&reference)?;
                self.patch(
                    id,
                    ItemPatch {
                        waiting: Some(None),
                        ..Default::default()
                    },
                )?;
                println!("{} no longer waits", self.name(id)?);
            }
            Cmd::Close {
                reference,
                outcome,
                to,
            } => self.close(&reference, &outcome, to)?,
            Cmd::Reopen { reference } => {
                let id = self.item(&reference)?;
                self.patch(
                    id,
                    ItemPatch {
                        closed: Some(None),
                        ..Default::default()
                    },
                )?;
                println!("{} is open again", self.name(id)?);
            }
            Cmd::Hide { reference } => self.hide(&reference, true)?,
            Cmd::Unhide { reference } => self.hide(&reference, false)?,
            Cmd::Rm { reference } => {
                let id = self.item(&reference)?;
                let name = self.name(id)?;
                if self.s().row(id)?.kind != "local" {
                    bail!(
                        "{} follows its source; it goes when that does",
                        self.name(id)?
                    );
                }
                self.patch(
                    id,
                    ItemPatch {
                        deleted: Some(true),
                        ..Default::default()
                    },
                )?;
                println!("{name} deleted (undo: brd restore {name})");
            }
            Cmd::Restore { number } => {
                let number = number.trim_start_matches('#');
                let id = self
                    .s()
                    .numbered(number.parse().context("an item's number")?)?;
                self.patch(
                    id,
                    ItemPatch {
                        deleted: Some(false),
                        ..Default::default()
                    },
                )?;
                println!("#{number} restored");
            }
            Cmd::Set {
                reference,
                field,
                value,
            } => self.set(&reference, &field, &value)?,
            Cmd::Comment { reference, text } => {
                self.write(self.item(&reference)?, Write::Comment(text))?;
            }
            Cmd::Ready { reference, off } => {
                let (id, prs) = self.prs(&reference)?;
                let m = MarkRequest { prs, on: !off };
                let ops = server::mark(&mut self.s(), id, &m)?;
                self.send(ops)?;
            }
            Cmd::Draft { reference, off } => {
                let (id, prs) = self.prs(&reference)?;
                let m = MarkRequest { prs, on: !off };
                let ops = server::draft(&mut self.s(), id, &m)?;
                self.send(ops)?;
            }
            Cmd::Ticket { reference, epic } => {
                let id = self.item(&reference)?;
                let op = server::new_ticket(&mut self.s(), id, epic)?;
                self.send(op.into_iter().collect())?;
            }
            Cmd::Diff { reference } => {
                let id = self.item(&reference)?;
                let d = self.s().detail(id)?;
                out.diff(&d);
            }
            Cmd::Push {
                references,
                description,
                force,
                dry_run,
            } => self.push(&references, PushRequest { description, force }, dry_run)?,
            Cmd::Drift => {
                let slug = self.slug()?;
                let mut n = 0;
                for r in self.s().view(&slug, true)?.rows {
                    for d in &r.drift {
                        n += 1;
                        let how = if d.fix.is_some() { "  (brd push)" } else { "" };
                        println!("{}: {}{how}", r.name(), against(d));
                    }
                }
                if n > 0 {
                    std::process::exit(1);
                }
            }
            Cmd::Sync => {
                let slug = self.slug()?;
                sync::run(&self.store, &slug)?;
                let v = self.s().view(&slug, false)?;
                let mut failed = false;
                for s in &v.sync {
                    match &s.error {
                        Some(e) => {
                            failed = true;
                            eprintln!("{}: {e}", s.source);
                        }
                        None => println!("{}: read", s.source),
                    }
                }
                let over =
                    |r: &&Row| r.epic() || matches!(r.status, Status::Hidden | Status::Closed);
                let open = v.rows.iter().filter(|r| !over(r)).count();
                println!("{open} open");
                if failed {
                    bail!("some sources couldn't be read; their last state stands");
                }
            }
            Cmd::Channel { id: Some(id), name } => {
                let name = name.unwrap_or_default();
                self.s().set_slack_channel(&id, &name)?;
                match name.trim().trim_start_matches('#').trim() {
                    "" => println!("Forgot the name of {}", id.trim()),
                    n => println!("{} is #{n}", id.trim()),
                }
            }
            Cmd::Channel { id: None, .. } => {
                for c in self.s().slack_channels()? {
                    let name = (c.name).map_or_else(|| out.dim("(unnamed)"), |n| format!("#{n}"));
                    let links = out.dim(&format!("({} links)", c.links));
                    println!("{:<12} {name}  {links}", c.channel);
                }
            }
            Cmd::Board(cmd) => self.board_cmd(cmd)?,
        }
        Ok(())
    }

    /// A bare ticket key or `repo#n` as the URL it stands for on this board.
    fn as_url(&self, s: &str) -> Result<String> {
        let slug = self.slug()?;
        let sources = self.s().board(&slug)?.sources;
        if is_ticket_key(s) {
            let site = sources
                .jira
                .context("the board has no Jira source; give the URL")?
                .site;
            return Ok(format!("https://{site}/browse/{s}"));
        }
        if let (Some((repo, n)), Some(g)) = (s.split_once('#'), &sources.github)
            && !repo.contains(['/', ':'])
            && n.parse::<u64>().is_ok()
        {
            return Ok(format!("{}/{s}", g.org));
        }
        Ok(sentry::upgrade(s))
    }

    fn close(&self, reference: &str, outcome: &str, to: Option<String>) -> Result<()> {
        let id = self.item(reference)?;
        let outcome = Outcome::parse(outcome).with_context(|| {
            let all: Vec<&str> = Outcome::ALL.iter().map(|o| o.key()).collect();
            format!("'{outcome}' is not one of {}", all.join(", "))
        })?;
        let row = self.s().row(id)?;
        if row.key.is_some() {
            bail!(
                "{} closes with its ticket: brd set {} status {}",
                row.name(),
                row.name(),
                if outcome == Outcome::WontDo {
                    "wont"
                } else {
                    "done"
                }
            );
        }
        let mut who = None;
        match (outcome, to) {
            (Outcome::HandedOff, to) => who = to,
            (_, Some(t)) => {
                let url = self.as_url(&t)?;
                if !row
                    .links
                    .iter()
                    .any(|l| l.url == url || l.short_text() == t)
                {
                    self.s().add_link(id, &url, None)?;
                }
            }
            _ => {}
        }
        let closed = Some(Some(Closed {
            outcome,
            to: who,
            at: None,
        }));
        self.patch(
            id,
            ItemPatch {
                closed,
                ..Default::default()
            },
        )?;
        println!(
            "{} closed: {}",
            self.name(id)?,
            outcome.name().to_lowercase()
        );
        Ok(())
    }

    fn hide(&self, reference: &str, hidden: bool) -> Result<()> {
        let id = self.item(reference)?;
        self.patch(
            id,
            ItemPatch {
                hidden: Some(hidden),
                ..Default::default()
            },
        )?;
        let how = if hidden { "hidden" } else { "no longer hidden" };
        println!("{} {how}", self.name(id)?);
        Ok(())
    }

    fn set(&self, reference: &str, field: &str, value: &str) -> Result<()> {
        let id = self.item(reference)?;
        match field {
            "status" => {
                let phase = Phase::parse(value).with_context(|| {
                    format!("'{value}' is not one of todo, progress, review, done, wont")
                })?;
                self.write(id, Write::Status(phase))
            }
            "priority" => {
                let p = Priority::parse(value).with_context(|| {
                    format!("'{value}' is not one of highest, high, medium, low, lowest")
                })?;
                let (op, in_doc) = server::set_priority(&mut self.s(), id, p)?;
                if in_doc {
                    println!(
                        "{}: priority written to the doc (not committed)",
                        self.name(id)?
                    );
                }
                self.send(op.into_iter().collect())
            }
            "assignee" => {
                let who = self.person(id, value)?;
                self.write(id, Write::Assignee(who))
            }
            _ => bail!("'{field}' is not one of status, priority, assignee"),
        }
    }

    fn person(&self, id: i64, name: &str) -> Result<Option<Person>> {
        if name.eq_ignore_ascii_case("none") {
            return Ok(None);
        }
        if name.eq_ignore_ascii_case("me") {
            let me = self.s().me()?.jira;
            return Ok(Some(
                me.context("run `brd sync` first: Jira hasn't said who you are")?,
            ));
        }
        let board = {
            let s = self.s();
            s.board_of(&s.item(id)?)?
        };
        let j = board.sources.jira.context("the board has no Jira source")?;
        let project = j
            .project
            .context("the board's Jira source names no project")?;
        let found = (Jira::new(&j.site).and_then(|api| api.people(&project, name)))
            .map_err(anyhow::Error::msg)?;
        match found.as_slice() {
            [one] => Ok(Some(one.clone())),
            [] => bail!("nobody assignable matches '{name}'"),
            many => {
                if let Some(p) = many.iter().find(|p| p.name.eq_ignore_ascii_case(name)) {
                    return Ok(Some(p.clone()));
                }
                let names: Vec<&str> = many.iter().map(|p| p.name.as_str()).collect();
                bail!("'{name}' could be {}", names.join(", "))
            }
        }
    }

    fn push(&self, references: &[String], req: PushRequest, dry_run: bool) -> Result<()> {
        let ids: Vec<i64> = if references.is_empty() {
            if req.description {
                bail!("name the items whose description to write");
            }
            let slug = self.slug()?;
            (self.s().view(&slug, true)?.rows.iter())
                // Other people's tickets are theirs to move, unless you name one.
                .filter(|r| r.mine && r.drift.iter().any(|d| d.fix.is_some()))
                .map(|r| r.id)
                .collect()
        } else {
            (references.iter().map(|r| self.item(r))).collect::<Result<_>>()?
        };
        if dry_run {
            for id in ids {
                let d = self.s().detail(id)?;
                self.out.diff(&d);
            }
            return Ok(());
        }
        let mut queued = vec![];
        for id in ids {
            queued.extend(server::push(&mut self.s(), id, &req)?);
        }
        if queued.is_empty() {
            println!("nothing to write");
        }
        self.send(queued)
    }

    fn brief(&self, session: &str) -> Result<()> {
        // Outside a board's directory there is still the branch, and what is claimed.
        let slug = self.slug();
        let here = branch().and_then(|b| self.s().find(None, &b).ok()?.first().copied());
        let mine = self.s().session_claims(session)?;
        let mut none = true;
        for (label, ids) in [
            ("This branch's item", here.into_iter().collect::<Vec<_>>()),
            ("Claimed by this session", mine),
        ] {
            for id in ids {
                let d = self.s().detail(id)?;
                println!("## {label}");
                self.out.item(&d);
                println!();
                none = false;
            }
        }
        let slug = match slug {
            Ok(s) => s,
            Err(e) if none => return Err(e),
            Err(_) => return Ok(()),
        };
        let view = self.s().view(&slug, false)?;
        println!("## Open on {}", view.board.name);
        let rows: Vec<&Row> = (view.rows.iter())
            .filter(|r| {
                !r.epic() && !matches!(r.status, Status::Todo | Status::Hidden | Status::Closed)
            })
            .collect();
        self.out.list(&rows, false);
        let todo = view.rows.iter().filter(|r| r.status == Status::Todo);
        println!("{} to do (`brd ls status:to-do`)", todo.count());
        Ok(())
    }

    fn board_cmd(&self, cmd: BoardCmd) -> Result<()> {
        match cmd {
            BoardCmd::New { slug, name } => {
                let b = self.s().create_board(NewBoard { slug, name })?;
                println!("Created board {}", b.slug);
            }
            BoardCmd::Ls { json } => {
                let all = self.s().summaries()?;
                if json {
                    return print_json(&all);
                }
                for b in all {
                    println!(
                        "{:<20} {:>3} open {:>3} ideas {:>3} questions  {}",
                        b.board.slug, b.open, b.ideas, b.questions, b.board.name
                    );
                }
            }
            BoardCmd::Sources { slug, set } => {
                if set {
                    let text = std::io::read_to_string(std::io::stdin())?;
                    let mut new: Sources = serde_json::from_str(&text).context("sources")?;
                    if let Some(d) = &mut new.docs {
                        if let (Some(rest), Some(home)) = (d.root.strip_prefix("~/"), env("HOME")) {
                            d.root = format!("{home}/{rest}");
                        }
                        let root = std::fs::canonicalize(&d.root)
                            .with_context(|| format!("docs root {}", d.root))?;
                        d.root = root.to_string_lossy().into_owned();
                        docs::read(&d.root).map_err(anyhow::Error::msg)?;
                    }
                    let was = self.s().view(&slug, true)?.rows;
                    self.s().set_sources(&slug, new)?;
                    let now = self.s().view(&slug, true)?.rows;
                    for r in was.iter().filter(|r| !now.iter().any(|n| n.id == r.id)) {
                        eprintln!(
                            "{} leaves the board: no ticket, doc or PR. {}",
                            r.name(),
                            r.title
                        );
                    }
                }
                print_json(&self.s().board(&slug)?.sources)?;
            }
            BoardCmd::Rename { slug, name } => {
                let p = BoardPatch {
                    name: Some(name),
                    ..Default::default()
                };
                let b = self.s().patch_board(&slug, p)?;
                println!("Board {} is now '{}'", b.slug, b.name);
            }
            BoardCmd::Archive { slug } => {
                let p = BoardPatch {
                    archived: Some(true),
                    ..Default::default()
                };
                self.s().patch_board(&slug, p)?;
                println!("Board {slug} is archived");
            }
        }
        Ok(())
    }
}

/// The checked-out branch, unless it is a default one.
fn branch() -> Option<String> {
    let out = Command::new("git")
        .args(["branch", "--show-current"])
        .output()
        .ok()?;
    let b = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!matches!(b.as_str(), "" | "master" | "main")).then_some(b)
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

    fn fact(&self, f: &Fact) -> String {
        let mut s = f.is.words().to_string();
        if let Some(t) = &f.target {
            let t = match &f.url {
                Some(u) => self.link(u, t),
                None => t.clone(),
            };
            s.push_str(&format!(" {t}"));
        }
        if f.count > 1 && f.is != Is::Differs {
            s.push_str(&format!(" +{}", f.count - 1));
        }
        s
    }

    /// By status. Ideas, epics and what is hidden are only counted, unless `all` asks for them.
    fn list(&self, rows: &[&Row], all: bool) {
        let listed = |r: &Row| all || !r.epic();
        for status in Status::ALL {
            let rows: Vec<&&Row> = (rows.iter())
                .filter(|r| r.status == status && listed(r))
                .collect();
            if rows.is_empty() {
                continue;
            }
            let head = format!("{} {}", status.words(), rows.len());
            if matches!(status, Status::Idea | Status::Hidden) && !all {
                let how = format!("{head} (brd ls status:{})", status.words());
                println!("{}", self.dim(&how));
                continue;
            }
            println!("{}", self.bold(&head));
            for r in rows {
                let name = r.name();
                let pad = " ".repeat(9usize.saturating_sub(name.chars().count()));
                let name = r
                    .url
                    .as_deref()
                    .map_or(name.clone(), |u| self.link(u, &name));
                let mut facts: Vec<String> = r.facts.iter().map(|f| self.fact(f)).collect();
                if let Some(c) = r.claim.as_ref().filter(|c| !c.stale) {
                    facts.insert(0, format!("claimed by {}", c.actor));
                }
                println!(
                    "  {name}{pad} {}  {}",
                    r.title,
                    self.dim(&facts.join(" · "))
                );
            }
        }
        let epics = rows.iter().filter(|r| !listed(r)).count();
        if epics > 0 {
            println!("{}", self.dim(&format!("epics {epics} (brd ls is:epic)")));
        }
    }

    fn item(&self, d: &Detail) {
        let r = &d.row;
        println!("{}", self.bold(&format!("{} {}", r.name(), r.title)));
        let mut facts = vec![r.kind.clone()];
        facts.extend(r.phase.map(|p| p.name().to_string()));
        facts.extend(r.priority.map(|p| p.name().to_lowercase()));
        facts.extend(r.assignee.as_ref().map(|a| a.name.clone()));
        facts.extend(
            r.parent
                .as_ref()
                .map(|p| format!("in {} {}", p.key, p.title)),
        );
        facts.extend(d.doc.as_ref().map(|d| d.path.clone()));
        println!("{}", self.dim(&facts.join(" · ")));
        for f in &r.facts {
            println!("  {}", self.fact(f));
        }
        if let Some(c) = &r.claim {
            let stale = if c.stale { ", stale" } else { "" };
            println!("  claimed by {} in {}{stale}", c.actor, c.place);
        }
        for a in &r.asks {
            println!("\nask {} from {}: {}", a.id, a.by, a.question);
            for (i, o) in a.options.iter().enumerate() {
                let d = if a.default.as_ref() == Some(o) {
                    " (default)"
                } else {
                    ""
                };
                println!("  {}. {o}{d}", i + 1);
            }
            if let Some(x) = &a.answer {
                println!("  answered: {x}");
            }
        }
        for o in &r.ops {
            let why = o.error.as_deref().unwrap_or("on its way");
            println!(
                "\n{} → {}: {why} (op {})",
                o.write.field(),
                o.write.text(),
                o.id
            );
        }
        if !r.brief.is_empty() {
            println!("\n{}", r.brief);
        }
        if let Some(c) = &r.closed {
            let to =
                c.to.as_deref()
                    .map(|t| format!(" to {t}"))
                    .unwrap_or_default();
            println!("\nclosed: {}{to}", c.outcome.name().to_lowercase());
        }
        let live: Vec<&RowPr> = r.prs.iter().filter(|p| p.pr.state.live()).collect();
        if !live.is_empty() {
            println!();
        }
        for p in live {
            let on = p
                .stacked_on
                .map(|n| format!(" on #{n}"))
                .unwrap_or_default();
            let is =
                p.is.iter()
                    .map(|i| i.words())
                    .collect::<Vec<_>>()
                    .join(", ");
            println!(
                "  {:<22} {is}{on}  {}",
                self.link(&p.pr.url, &p.pr.id().short()),
                self.dim(p.pr.bare_title())
            );
        }
        let over = r.prs.iter().filter(|p| !p.pr.state.live()).count();
        if over > 0 {
            println!("  {}", self.dim(&format!("{over} PRs merged or closed")));
        }
        if !d.judgings.is_empty() {
            println!();
        }
        for j in &d.judgings {
            let moved = matches!(j.state, Judged::Ready | Judged::NotReady) && j.moved(r);
            let moved = if moved { ", moved since" } else { "" };
            println!("  judged {}{moved}", judging(j));
        }
        if let Some(j) = (d.judgings.iter()).find(|j| j.state != Judged::Running) {
            println!("\n{}\n", j.text);
        }
        if !r.drift.is_empty() {
            println!();
        }
        for x in &r.drift {
            println!("  {}", against(x));
        }
        if !r.sentry.is_empty() || !r.seen.is_empty() || !r.links.is_empty() {
            println!();
        }
        for s in &r.sentry {
            let last = s.last_seen.get(..16).unwrap_or(&s.last_seen);
            println!(
                "  {} {} ({} events, last {last}Z)",
                self.link(&s.url, &s.id),
                s.title,
                s.count
            );
        }
        for o in &r.seen {
            let at = o.at.as_deref().unwrap_or_default();
            let place = o.place.as_deref().unwrap_or_default();
            println!("  seen {} {place} {}", at.get(..16).unwrap_or(at), o.text);
        }
        for l in &r.links {
            println!("  [{}] {}  {}", l.id, l.text(), self.dim(&l.url));
        }
    }

    fn activity(&self, a: &Activity) {
        let at = a.at.get(..16).unwrap_or(&a.at).replace('T', " ");
        let on = if a.on == "item" {
            String::new()
        } else {
            format!("{} ", a.on)
        };
        let parts: Vec<String> = (a.changes.iter())
            .map(|c| match (&c.from, &c.to) {
                (Value::Null, to) => format!("{}: {}", c.field, short(to)),
                (from, to) => format!("{}: {} → {}", c.field, short(from), short(to)),
            })
            .collect();
        println!(
            "{} {on}{}",
            self.dim(&format!("{at} {:<8}", a.by)),
            parts.join("; ")
        );
    }

    fn diff(&self, d: &Detail) {
        println!(
            "{}",
            self.bold(&format!("{} {}", d.row.name(), d.row.title))
        );
        for x in &d.row.drift {
            println!("  {}: {} → {}", x.field, x.have, x.want);
        }
        if let Some(p) = &d.projection {
            if derive::hash(&p.have) == derive::hash(&p.want) {
                println!("  description: same as the doc");
                return;
            }
            let whose = if p.edited {
                "not written by brd"
            } else {
                "from the doc, out of date"
            };
            println!("  description, in Jira ({whose}) and from the doc:");
            let (have, want) = (derive::unpinned(&p.have), derive::unpinned(&p.want));
            for (side, l) in words::lines(&ended(&have), &ended(&want)) {
                let (sign, color) = match side {
                    words::Side::Both => continue,
                    words::Side::Old => ("-", "31"),
                    words::Side::New => ("+", "32"),
                };
                println!(
                    "{}",
                    self.style(color, &format!("  {sign} {}", l.trim_end()))
                );
            }
        }
    }
}

/// A run of the reviewer in a line.
fn judging(j: &Judging) -> String {
    let time = |t: &str| chrono::DateTime::parse_from_rfc3339(t).ok();
    let ended = j.ended.as_deref().and_then(time);
    let lasted = time(&j.at).map(|from| {
        let to = ended.unwrap_or_else(|| chrono::Utc::now().into());
        judging::lasted((to - from).num_seconds())
    });
    let lasted = lasted.filter(|_| ended.is_some() || j.state == Judged::Running);
    let at = j.at.get(..16).unwrap_or(&j.at).replace('T', " ");
    let spent = Some(j.spent()).filter(|s| !s.is_empty());
    let all: Vec<String> = [
        Some(j.state.words().into()),
        Some(j.model.clone()),
        lasted,
        spent,
    ]
    .into_iter()
    .flatten()
    .collect();
    format!("{at}Z {}", all.join(" · "))
}

/// With its last line ended like the others.
fn ended(text: &str) -> String {
    text.lines().map(|l| format!("{l}\n")).collect()
}

fn against(d: &Drift) -> String {
    match &d.rule {
        Some(rule) => format!("{} is {}. {rule}", d.field, d.have),
        None => format!("{} is {}, not {}", d.field, d.have, d.want),
    }
}

fn short(v: &Value) -> String {
    let s = match v {
        Value::Null => return "none".into(),
        Value::String(s) => s.replace('\n', " "),
        Value::Object(o) => (o.values())
            .filter_map(|v| v.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        v => v.to_string(),
    };
    if s.chars().count() > 80 {
        s.chars().take(79).chain(['…']).collect()
    } else {
        s
    }
}
