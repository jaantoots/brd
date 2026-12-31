//! SQLite persistence. Local records are append-only: every mutation inserts one `txns` row plus
//! revision rows. What came from a source is a cache (see DESIGN.md "Storage").

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, Row as SqlRow, ToSql, TransactionBehavior, params};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::sources::docs::{self, Tracks};
use crate::{adf, events, links};
use brd_model::derive::{Local, Me, Pushed, World, hash, project};
use brd_model::review::{Marking, Progress};
use brd_model::rules::{Rules, Shows};
use brd_model::*;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Conflict(String),
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

const SCHEMA_VERSION: i64 = 8;
/// A reviewer not heard of for this long has died, in seconds.
const JUDGE_DEAD: i64 = 30;

pub struct Store {
    conn: Connection,
    pub(crate) actor: String,
    path: Option<PathBuf>,
}

/// A write in progress. The `txns` row is created lazily so no-op edits leave no trace.
struct Tx<'a> {
    tx: rusqlite::Transaction<'a>,
    actor: &'a str,
    txn_id: Option<i64>,
}

impl Tx<'_> {
    fn txn(&mut self) -> Result<i64> {
        if let Some(id) = self.txn_id {
            return Ok(id);
        }
        self.tx.execute(
            "INSERT INTO txns (at, actor) VALUES (?1, ?2)",
            params![now(), self.actor],
        )?;
        let id = self.tx.last_insert_rowid();
        self.txn_id = Some(id);
        Ok(id)
    }
}

pub fn now() -> String {
    ago(0)
}

/// The time `secs` seconds ago.
fn ago(secs: i64) -> String {
    (chrono::Utc::now() - chrono::Duration::seconds(secs))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// Changes by a person at the keyboard, or brd's own.
const YOURS: &str =
    "(actor = 'web' OR actor = 'cli' OR actor LIKE 'cli:%' OR actor IN ('migration', 'sync'))";

pub fn is_you(actor: &str) -> bool {
    actor == "web" || actor == "cli" || actor.starts_with("cli:")
}

/// Who events are from when they are news, rather than something done for the session to act on.
const NEWS: &str = "('github', 'reviewer')";

/// Something the session on an item is to be told.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub id: i64,
    /// What the item goes by.
    pub item: String,
    pub actor: String,
    pub text: String,
}

/// How a reviewer's run ended.
#[derive(Debug)]
pub struct Judgement {
    /// Whether it is ready and what was found, or why there is no verdict.
    pub verdict: std::result::Result<(bool, String), String>,
    pub prs: Vec<(PrId, String)>,
    pub steps: u32,
    pub tokens: Option<Tokens>,
    pub cost: Option<f64>,
}

/// Everything one pass over a board's sources brought back. A source that failed is `None` and
/// changes nothing.
#[derive(Default)]
pub struct Fetched {
    /// The docs under a root, with the rules beside them.
    pub docs: Option<(String, Tracks)>,
    /// The tickets that are the board's items.
    pub tickets: Option<Vec<Ticket>>,
    /// Tickets, PRs and Sentry issues that items refer to.
    pub referred: Vec<Remote>,
    /// Tickets asked for by key that Jira doesn't have.
    pub missing: Vec<String>,
    /// PRs GitHub hasn't yet decided the mergeability of.
    pub unsure: HashSet<PrId>,
    pub signals: Vec<(String, Vec<Signal>)>,
    pub me: Me,
    /// `(source, error)` for every source that was asked.
    pub states: Vec<(String, Option<String>)>,
}

/// What a pass has to look up beyond the board's own searches.
#[derive(Debug, Default)]
pub struct Wanted {
    pub tickets: HashSet<String>,
    pub prs: HashSet<PrId>,
    /// `(id, api organisation, link URL)`
    pub sentry: Vec<(String, String)>,
    /// PRs already stored, by key: `(updated_at, still open)`.
    pub known: HashMap<String, (String, bool)>,
    pub me: Me,
}

impl Store {
    pub fn open(path: &Path, actor: impl Into<String>) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| Error::BadRequest(format!("cannot create {}: {e}", dir.display())))?;
        }
        Self::init(Connection::open(path)?, actor.into(), Some(path))
    }

    #[cfg(test)]
    pub fn open_in_memory(actor: &str) -> Result<Self> {
        Self::init(Connection::open_in_memory()?, actor.into(), None)
    }

    fn init(mut conn: Connection, actor: String, path: Option<&Path>) -> Result<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        // Switching to WAL needs an exclusive lock and doesn't go through the busy handler,
        // so concurrent first opens of a fresh DB can get SQLITE_BUSY here; retry.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while let Err(e) = conn.pragma_update(None, "journal_mode", "WAL") {
            if std::time::Instant::now() >= deadline
                || e.sqlite_error_code() != Some(rusqlite::ErrorCode::DatabaseBusy)
            {
                return Err(e.into());
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(Error::BadRequest(format!(
                "database schema v{version} is newer than this brd (v{SCHEMA_VERSION})"
            )));
        }
        if (1..3).contains(&version) {
            return Err(Error::BadRequest(format!(
                "database schema v{version} is too old: open it once with brd 0.1"
            )));
        }
        // Hold the write lock while checking again and migrating, so a CLI command and the
        // server opening the same DB don't both run the migration.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if (1..SCHEMA_VERSION).contains(&version)
            && let Some(path) = path
        {
            back_up(path, version)?;
        }
        Tx {
            tx,
            actor: "migration",
            txn_id: None,
        }
        .migrate(version)?;
        Ok(Self {
            conn,
            actor,
            path: path.map(Path::to_path_buf),
        })
    }

    /// One transaction, which also tells open pages that something changed.
    fn write<T>(&mut self, f: impl FnOnce(&mut Tx) -> Result<T>) -> Result<T> {
        let actor = self.actor.clone();
        self.write_as(&actor, f)
    }

    fn write_as<T>(&mut self, actor: &str, f: impl FnOnce(&mut Tx) -> Result<T>) -> Result<T> {
        let mut tx = Tx {
            tx: self
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)?,
            actor,
            txn_id: None,
        };
        let before = tx.tx.total_changes();
        let out = f(&mut tx)?;
        if tx.tx.total_changes() != before {
            tx.tx.execute("UPDATE pulse SET n = n + 1", [])?;
        }
        tx.tx.commit()?;
        Ok(out)
    }

    /// Changes with every write, by any process.
    pub fn pulse(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("SELECT n FROM pulse", [], |r| r.get(0))?)
    }

    // ---- reviews ----

    /// Note what a PR changes at its head. Gives the ids you have marked, and the head you saw
    /// before when it was another. `looking` is as in `review::open`.
    pub fn opened(
        &mut self,
        pr: &Pr,
        lines: &[&str],
        looking: bool,
    ) -> Result<(Vec<String>, Option<String>)> {
        let key = pr.id().key();
        self.write(|tx| {
            let (marks, seen) = (tx.tx)
                .query_row(
                    "SELECT marks, seen FROM reviews WHERE pr = ?1",
                    [&key],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .optional()?
                .unwrap_or_default();
            let marked: HashSet<&str> = marks.split(' ').collect();
            let left = lines.iter().filter(|l| !marked.contains(*l)).count() as u32;
            let now_seen = if looking { &pr.head_sha } else { &seen };
            tx.tx.execute(
                "INSERT INTO reviews (pr, seen, head, total, left_, lines, marks)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT (pr) DO UPDATE SET seen = excluded.seen, head = excluded.head,
                   total = excluded.total, left_ = excluded.left_, lines = excluded.lines
                 WHERE (seen, head, lines) IS NOT (excluded.seen, excluded.head, excluded.lines)",
                params![
                    key,
                    now_seen,
                    pr.head_sha,
                    lines.len() as u32,
                    left,
                    lines.join(" "),
                    marks
                ],
            )?;
            // Newer than the last sync brought: else it would be counted again until the next.
            if let Some(Remote::Pr(mut old)) = remote(&tx.tx, &key)?
                && old.head_sha != pr.head_sha
                && old.updated_at <= pr.updated_at
            {
                old.head_sha.clone_from(&pr.head_sha);
                save_remote(&tx.tx, &Remote::Pr(old), false)?;
            }
            let ids = marks.split(' ').filter(|i| !i.is_empty()).map(String::from);
            let before = (!seen.is_empty() && seen != pr.head_sha).then_some(seen);
            Ok((ids.collect(), before))
        })
    }

    /// The item that shows a PR, and its board. One that is still going, if there is.
    pub fn item_of(&self, id: &PrId) -> Result<Option<(String, i64)>> {
        let mut found = None;
        for b in self.list_boards(false)? {
            for r in self.rows(&b)? {
                if r.prs.iter().any(|p| p.pr.id().key() == id.key()) {
                    if r.status != Status::Closed {
                        return Ok(Some((b.slug, r.id)));
                    }
                    found = Some((b.slug.clone(), r.id));
                }
            }
        }
        Ok(found)
    }

    /// Mark lines of a PR as reviewed, or no longer.
    pub fn mark_lines(&mut self, id: &PrId, m: &Marking) -> Result<()> {
        if m.ids
            .iter()
            .any(|i| i.is_empty() || i.contains(char::is_whitespace))
        {
            return Err(Error::BadRequest("not the id of a line".into()));
        }
        let key = id.key();
        self.write(|tx| {
            let (marks, lines) = (tx.tx)
                .query_row(
                    "SELECT marks, lines FROM reviews WHERE pr = ?1",
                    [&key],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .optional()?
                .ok_or_else(|| Error::NotFound(format!("{} hasn't been opened", id.short())))?;
            let mut all: Vec<&str> = marks.split(' ').filter(|i| !i.is_empty()).collect();
            let given: HashSet<&str> = m.ids.iter().map(String::as_str).collect();
            all.retain(|i| !given.contains(i));
            if m.on {
                all.extend(m.ids.iter().map(String::as_str));
            }
            let marked: HashSet<&str> = all.iter().copied().collect();
            let lines = lines.split(' ').filter(|l| !l.is_empty());
            let left = lines.filter(|l| !marked.contains(l)).count() as u32;
            tx.tx.execute(
                "UPDATE reviews SET marks = ?2, left_ = ?3 WHERE pr = ?1",
                params![key, all.join(" "), left],
            )?;
            Ok(())
        })
    }

    /// Open PRs that you have begun, whose head isn't the one last counted, with that head.
    pub fn moved(&self) -> Result<Vec<(PrId, String)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT pr, head FROM reviews WHERE seen <> '' OR marks <> ''")?;
        let counted = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<HashMap<_, _>>>()?;
        Ok((remotes(&self.conn)?.into_values())
            .filter_map(|r| match r {
                Remote::Pr(p) if p.state.live() && !p.head_sha.is_empty() => Some(p),
                _ => None,
            })
            .filter(|p| counted.get(&p.id().key()).is_some_and(|h| *h != p.head_sha))
            .map(|p| (p.id(), p.head_sha))
            .collect())
    }

    // ---- boards ----

    pub fn list_boards(&self, include_archived: bool) -> Result<Vec<Board>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {BOARD_COLS} FROM board_current WHERE ?1 OR archived = 0 ORDER BY slug"
        ))?;
        let rows = stmt.query_map([include_archived], board_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn board(&self, slug: &str) -> Result<Board> {
        find_board(&self.conn, slug)
    }

    pub fn create_board(&mut self, new: NewBoard) -> Result<Board> {
        let slug = new.slug.trim().to_string();
        validate_slug(&slug)?;
        let name = (new.name.map(|n| n.trim().to_string()))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| slug.clone());
        self.write(|tx| {
            ensure_slug_free(&tx.tx, &slug, None)?;
            let txn = tx.txn()?;
            tx.tx.execute("INSERT INTO boards DEFAULT VALUES", [])?;
            let board = Board {
                id: tx.tx.last_insert_rowid(),
                rev: 1,
                slug,
                name,
                sources: Sources::default(),
                archived: false,
                updated_at: String::new(),
            };
            insert_board_rev(&tx.tx, txn, &board)?;
            board_by_id(&tx.tx, board.id)
        })
    }

    pub fn patch_board(&mut self, slug: &str, patch: BoardPatch) -> Result<Board> {
        self.revise_board(slug, patch.base_rev, |b| {
            if let Some(s) = patch.slug {
                b.slug = s.trim().to_string();
            }
            if let Some(n) = patch.name {
                b.name = n.trim().to_string();
            }
            if let Some(a) = patch.archived {
                b.archived = a;
            }
        })
    }

    /// Not part of `BoardPatch`: an exec source is a command, so only the CLI sets sources.
    pub fn set_sources(&mut self, slug: &str, sources: Sources) -> Result<Board> {
        let board = self.revise_board(slug, None, |b| b.sources = sources)?;
        if board.sources.synced() {
            self.write(|tx| {
                for i in board_items(&tx.tx, board.id)? {
                    let next = ItemState {
                        deleted: i.ticket.is_none()
                            && i.doc.is_none()
                            && i.pr.is_none()
                            && adopts(&board, &i).is_none(),
                        // How it ended is for its source to say.
                        closed: None,
                        ..ItemState::of(&i)
                    };
                    revise_item(tx, &i, &next)?;
                }
                Ok(())
            })?;
        }
        Ok(board)
    }

    fn revise_board(
        &mut self,
        slug: &str,
        base_rev: Option<i64>,
        edit: impl FnOnce(&mut Board),
    ) -> Result<Board> {
        self.write(|tx| {
            let cur = find_board(&tx.tx, slug)?;
            check_rev("board", &cur.slug, cur.rev, base_rev)?;
            let mut next = cur.clone();
            edit(&mut next);
            if next == cur {
                return Ok(cur);
            }
            if next.name.is_empty() {
                return Err(Error::BadRequest("board name cannot be empty".into()));
            }
            validate_slug(&next.slug)?;
            if next.slug != cur.slug {
                ensure_slug_free(&tx.tx, &next.slug, Some(cur.id))?;
            }
            next.rev += 1;
            let txn = tx.txn()?;
            insert_board_rev(&tx.tx, txn, &next)?;
            board_by_id(&tx.tx, cur.id)
        })
    }

    // ---- items ----

    pub fn item(&self, id: i64) -> Result<Item> {
        item_by_id(&self.conn, id)
    }

    /// The item's board, with what it leaves to its docs repo filled in.
    pub fn board_of(&self, item: &Item) -> Result<Board> {
        self.filled(board_by_id(&self.conn, item.board_id)?)
    }

    pub fn filled(&self, mut board: Board) -> Result<Board> {
        rules(&self.conn, &board)?.fill(&mut board.sources);
        Ok(board)
    }

    /// The rules beside a board's docs, as last read.
    pub fn rules(&self, board: &Board) -> Result<Rules> {
        rules(&self.conn, board)
    }

    pub fn create_item(&mut self, board_slug: &str, new: NewItem) -> Result<Item> {
        self.write(|tx| {
            let board = find_board(&tx.tx, board_slug)?;
            if board.archived {
                return Err(Error::BadRequest(format!(
                    "board '{}' is archived",
                    board.slug
                )));
            }
            if board.sources.synced() {
                return Err(Error::BadRequest(format!(
                    "'{}' takes its items from its sources: add a doc, ticket or PR there",
                    board.slug
                )));
            }
            let state = ItemState {
                title: one_line("title", &new.title)?,
                brief: check_brief(new.brief.as_deref().unwrap_or(""), "")?,
                ..Default::default()
            };
            let id = insert_item(tx, board.id, &state)?;
            for url in &new.links {
                add_link(tx, id, url, None)?;
            }
            item_by_id(&tx.tx, id)
        })
    }

    pub fn patch_item(&mut self, id: i64, patch: ItemPatch) -> Result<Item> {
        let id = canonical(&self.conn, id)?;
        self.write(|tx| {
            let cur = item_by_id(&tx.tx, id)?;
            check_rev("item", &called(&cur), cur.rev, patch.base_rev)?;
            let mut next = ItemState::of(&cur);
            let board = board_by_id(&tx.tx, cur.board_id)?;
            let sourced = board.sources.synced();
            if sourced && matches!(patch.closed, Some(Some(_))) {
                return Err(Error::BadRequest(format!(
                    "{} closes with its ticket, doc or PR",
                    called(&cur)
                )));
            }
            let own = cur.ticket.is_none() && cur.doc.is_none() && cur.pr.is_none();
            if sourced && own && cur.deleted && patch.deleted == Some(false) {
                return Err(Error::BadRequest(
                    "its board takes its items from its sources now".into(),
                ));
            }
            if let Some(t) = patch.title {
                next.title = one_line("title", &t)?;
            }
            if let Some(b) = patch.brief {
                next.brief = check_brief(&b, &cur.brief)?;
            }
            if let Some(w) = patch.waiting {
                next.waiting = w.map(check_waiting).transpose()?;
            }
            if let Some(h) = patch.hidden {
                // Opening it again may put it back out of sight.
                if h && patch.closed.is_none() && with_world(&tx.tx, &board, |w| Ok(w.ended(&cur)))?
                {
                    return Err(Error::BadRequest(format!("{} is closed", called(&cur))));
                }
                next.hidden = h;
            }
            if let Some(c) = patch.closed {
                next.closed = c.map(|c| check_closed(c, &cur)).transpose()?;
                // You closed it, so nothing is left to tell anyone.
                if is_you(tx.actor) && next.closed.is_some() && cur.closed.is_none() {
                    untell(&tx.tx, id)?;
                }
                if next.closed.is_some() {
                    next.waiting = None;
                    next.hidden = false;
                    tx.tx
                        .execute("DELETE FROM claims WHERE item_id = ?1", [id])?;
                }
            }
            if let Some(d) = patch.deleted {
                next.deleted = d;
            }
            revise_item(tx, &cur, &next)
        })
    }

    // ---- links ----

    pub fn add_link(&mut self, item_id: i64, url: &str, label: Option<String>) -> Result<Link> {
        let item_id = canonical(&self.conn, item_id)?;
        self.write(|tx| {
            item_by_id(&tx.tx, item_id)?;
            add_link(tx, item_id, url, label)
        })
    }

    pub fn remove_link(&mut self, id: i64) -> Result<Link> {
        self.write(|tx| {
            let (cur, removed) = link_by_id(&tx.tx, id)?;
            if removed {
                return Err(Error::Conflict(format!("link {id} was already removed")));
            }
            let txn = tx.txn()?;
            tx.tx.execute(
                "INSERT INTO link_revs (link_id, rev, txn_id, kind, ref, url, label, removed)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1)",
                params![
                    id,
                    cur.rev + 1,
                    txn,
                    cur.kind,
                    cur.reference.to_string(),
                    cur.url,
                    cur.label
                ],
            )?;
            Ok(link_by_id(&tx.tx, id)?.0)
        })
    }

    /// Slack channels that are named or linked from a live link, with live link counts.
    pub fn slack_channels(&self) -> Result<Vec<SlackChannel>> {
        let mut stmt = self.conn.prepare(
            "WITH used AS (SELECT json_extract(ref, '$.channel') AS channel, COUNT(*) AS n
                           FROM link_current WHERE kind = 'slack' AND removed = 0 GROUP BY 1)
             SELECT c.channel, sc.name, COALESCE(u.n, 0)
             FROM (SELECT channel FROM used UNION SELECT channel FROM slack_channels) c
             LEFT JOIN slack_channels sc ON sc.channel = c.channel
             LEFT JOIN used u ON u.channel = c.channel
             ORDER BY sc.name IS NULL DESC, sc.name, c.channel",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(SlackChannel {
                channel: r.get(0)?,
                name: r.get(1)?,
                links: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Name a Slack channel by ID (a leading `#` is dropped); an empty name forgets it.
    pub fn set_slack_channel(&mut self, channel: &str, name: &str) -> Result<()> {
        let channel = channel.trim();
        let valid = !channel.is_empty() && channel.chars().all(|c| c.is_ascii_alphanumeric());
        if !valid {
            return Err(Error::BadRequest(format!(
                "not a Slack channel ID: '{channel}' (e.g. C0123ABCDEF)"
            )));
        }
        let name = name.trim().trim_start_matches('#').trim();
        if name.chars().any(char::is_control) {
            return Err(Error::BadRequest(
                "channel name has control characters".into(),
            ));
        }
        self.write(|tx| {
            if name.is_empty() {
                tx.tx
                    .execute("DELETE FROM slack_channels WHERE channel = ?1", [channel])?;
            } else {
                tx.tx.execute(
                    "INSERT INTO slack_channels (channel, name) VALUES (?1, ?2)
                     ON CONFLICT (channel) DO UPDATE SET name = excluded.name",
                    [channel, name],
                )?;
            }
            Ok(())
        })
    }

    // ---- coordination ----

    /// Put `session` on an item. Fails while another session's claim is live, unless `take`.
    pub fn claim(&mut self, item_id: i64, session: &str, place: &str, take: bool) -> Result<Claim> {
        let item_id = canonical(&self.conn, item_id)?;
        self.write(|tx| {
            item_by_id(&tx.tx, item_id)?;
            if let Some(c) = claims(&tx.tx)?.remove(&item_id)
                && c.session != session
                && !c.stale
                && !take
            {
                return Err(Error::Conflict(format!(
                    "{} is claimed by {} in {} (active {}); --take takes it over",
                    called(&item_by_id(&tx.tx, item_id)?),
                    c.actor,
                    c.place,
                    c.beat
                )));
            }
            // It reads how things stand; the news was for the session before.
            tx.tx.execute(
                &format!(
                    "UPDATE events SET told = '' WHERE item_id = ?1 AND told IS NULL AND actor IN {NEWS}
                     AND NOT EXISTS (SELECT 1 FROM claims WHERE item_id = ?1 AND session = ?2)"
                ),
                params![item_id, session],
            )?;
            let at = now();
            tx.tx.execute(
                "INSERT INTO claims (item_id, actor, session, place, at, beat)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?5)
                 ON CONFLICT (item_id) DO UPDATE SET
                   at = CASE WHEN session = excluded.session THEN at ELSE excluded.at END,
                   actor = excluded.actor, session = excluded.session,
                   place = excluded.place, beat = excluded.beat",
                params![item_id, tx.actor, session, place, at],
            )?;
            Ok(claims(&tx.tx)?.remove(&item_id).expect("just claimed"))
        })
    }

    pub fn release(&mut self, item_id: i64) -> Result<()> {
        let item_id = canonical(&self.conn, item_id)?;
        self.write(|tx| {
            tx.tx
                .execute("DELETE FROM claims WHERE item_id = ?1", [item_id])?;
            Ok(())
        })
    }

    /// Renew the session's claims: it is still there.
    pub fn beat(&mut self, session: &str) -> Result<()> {
        // At most once a minute, so a busy agent doesn't make every open page refetch.
        self.write(|tx| {
            tx.tx.execute(
                "UPDATE claims SET beat = ?2 WHERE session = ?1 AND beat < ?3",
                params![session, now(), ago(60)],
            )?;
            Ok(())
        })
    }

    pub fn session_claims(&self, session: &str) -> Result<Vec<i64>> {
        let mut stmt = self
            .conn
            .prepare("SELECT item_id FROM claims WHERE session = ?1 ORDER BY at")?;
        let rows = stmt.query_map([session], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---- judging ----

    /// Note that a reviewer starts on an item. One at a time does.
    pub fn start_judging(&mut self, item: i64, model: &str) -> Result<i64> {
        let name = self.row(item)?.name();
        let actor = self.actor.clone();
        self.write(|tx| {
            let running: bool = tx.tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM judgings WHERE item_id = ?1 AND ended IS NULL AND beat > ?2)",
                params![item, ago(JUDGE_DEAD)],
                |r| r.get(0),
            )?;
            if running {
                return Err(Error::Conflict(format!("{name} is being judged already")));
            }
            tx.tx.execute(
                "INSERT INTO judgings (item_id, at, actor, model, beat) VALUES (?1, ?2, ?3, ?4, ?2)",
                params![item, now(), actor, model],
            )?;
            Ok(tx.tx.last_insert_rowid())
        })
    }

    /// It still runs, and this is how far it is.
    pub fn judging_goes_on(&mut self, id: i64, steps: u32, doing: &str) -> Result<()> {
        // Apart, as pages needn't hear of a beat.
        self.conn.execute(
            "UPDATE judgings SET beat = ?2 WHERE id = ?1",
            params![id, now()],
        )?;
        self.write(|tx| {
            tx.tx.execute(
                "UPDATE judgings SET steps = ?2, doing = ?3
                 WHERE id = ?1 AND (steps, doing) IS NOT (?2, ?3)",
                params![id, steps, doing],
            )?;
            Ok(())
        })
    }

    /// Keep what came of a run, and tell the session on the item of a verdict, unless it is `asker`, which
    /// has it already.
    pub fn judged(&mut self, id: i64, j: &Judgement, asker: Option<&str>) -> Result<()> {
        let (ready, text) = match &j.verdict {
            Ok((ready, text)) => (Some(*ready), text),
            Err(why) => (None, why),
        };
        self.write(|tx| {
            tx.tx.execute(
                "UPDATE judgings SET ended = ?2, steps = ?3, prs = ?4, ready = ?5, text = ?6,
                   tokens = ?7, cost = ?8, doing = '' WHERE id = ?1",
                params![
                    id,
                    now(),
                    j.steps,
                    json!(j.prs).to_string(),
                    ready,
                    text,
                    j.tokens.map(|t| json!(t).to_string()),
                    j.cost,
                ],
            )?;
            // Not the one it began with, if that has turned out to be part of another.
            let item = "SELECT item_id FROM judgings WHERE id = ?1";
            let item: i64 = tx.tx.query_row(item, [id], |r| r.get(0))?;
            let claim = claims(&tx.tx)?.remove(&item);
            if let Some(ready) = ready
                && claim.is_some_and(|c| Some(c.session.as_str()) != asker)
            {
                let text = match (ready, text.trim().contains('\n')) {
                    (true, false) => "judged it ready",
                    (true, true) => "judged it ready, with remarks: see `brd show`",
                    (false, _) => "judged it not ready: see `brd show`",
                };
                let row = row(&tx.tx, item)?;
                let run = judgings(&tx.tx, "id = ?2", &[&id])?.pop();
                let moved = match run.is_some_and(|j| j.moved(&row)) {
                    true => "; its PRs have moved since",
                    false => "",
                };
                add_event(&tx.tx, item, "reviewer", &format!("{text}{moved}"))?;
            }
            Ok(())
        })
    }

    /// Every run on an item, or on any, the last first.
    pub fn judgings(&self, item: Option<i64>) -> Result<Vec<Judging>> {
        judgings(&self.conn, "?2 IS NULL OR item_id = ?2", &[&item])
    }

    // ---- events ----

    /// Say something to the session on an item, or to the next one that claims it.
    pub fn say(&mut self, item_id: i64, text: &str) -> Result<()> {
        let text = text.trim();
        if text.is_empty() {
            return Err(Error::BadRequest("there is nothing to say".into()));
        }
        self.note(item_id, &format!("said: {text}"))
    }

    /// Note what was done about an item, for the session on it. What an agent does isn't: it knows, or
    /// says so.
    pub fn did(&mut self, item_id: i64, what: &str) -> Result<()> {
        match is_you(&self.actor) {
            true => self.note(item_id, what),
            false => Ok(()),
        }
    }

    fn note(&mut self, item_id: i64, text: &str) -> Result<()> {
        let item_id = canonical(&self.conn, item_id)?;
        self.write(|tx| {
            item_by_id(&tx.tx, item_id)?;
            add_event(&tx.tx, item_id, tx.actor, text)
        })
    }

    /// What sessions with a claim have yet to be told, or one of them, oldest first.
    pub fn untold(&self, session: Option<&str>) -> Result<Vec<(String, Event)>> {
        let mut stmt = self.conn.prepare(
            "SELECT c.session, e.id, e.item_id, e.actor, e.text
             FROM events e JOIN claims c ON c.item_id = e.item_id
             WHERE e.told IS NULL AND (?1 IS NULL OR c.session = ?1) ORDER BY e.id",
        )?;
        let found = stmt
            .query_map([session], |r| {
                let e = Event {
                    id: r.get(1)?,
                    item: String::new(),
                    actor: r.get(3)?,
                    text: r.get(4)?,
                };
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(2)?, e))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut names: HashMap<i64, String> = HashMap::new();
        (found.into_iter())
            .map(|(session, id, e)| {
                let item = match names.get(&id) {
                    Some(n) => n.clone(),
                    None => self.row(id)?.name(),
                };
                names.insert(id, item.clone());
                Ok((session, Event { item, ..e }))
            })
            .collect()
    }

    pub fn told(&mut self, ids: &[i64], session: &str) -> Result<()> {
        self.write(|tx| {
            for id in ids {
                tx.tx.execute(
                    "UPDATE events SET told = ?2 WHERE id = ?1",
                    params![id, session],
                )?;
            }
            Ok(())
        })
    }

    /// The process is in this session now. `cleared`, it goes on with what the one before had claimed.
    pub fn enter(&mut self, pid: u32, session: &str, cleared: bool) -> Result<()> {
        let before = self.session_in(pid)?;
        self.write(|tx| {
            if let Some(before) = before.filter(|_| cleared) {
                tx.tx.execute(
                    "UPDATE claims SET session = ?2 WHERE session = ?1",
                    [&before, session],
                )?;
            }
            tx.tx.execute(
                "INSERT INTO sessions (pid, id) VALUES (?1, ?2)
                 ON CONFLICT (pid) DO UPDATE SET id = excluded.id",
                params![pid, session],
            )?;
            Ok(())
        })
    }

    pub fn session_in(&self, pid: u32) -> Result<Option<String>> {
        Ok((self.conn)
            .query_row("SELECT id FROM sessions WHERE pid = ?1", [pid], |r| {
                r.get(0)
            })
            .optional()?)
    }

    /// Whether a session is on any item.
    pub fn claimed(&self) -> Result<bool> {
        Ok(claims(&self.conn)?.values().any(|c| !c.stale))
    }

    /// Tell no session what none has been told of an item. News of it stays: it isn't yours.
    pub fn untell(&mut self, item_id: i64) -> Result<()> {
        let item_id = canonical(&self.conn, item_id)?;
        self.write(|tx| {
            item_by_id(&tx.tx, item_id)?;
            untell(&tx.tx, item_id)
        })
    }

    pub fn add_occurrence(&mut self, item_id: i64, o: Occurrence) -> Result<()> {
        let item_id = canonical(&self.conn, item_id)?;
        let o = Occurrence {
            at: Some(o.at.filter(|a| !a.is_empty()).unwrap_or_else(now)),
            place: o.place.filter(|p| !p.trim().is_empty()),
            text: short("occurrence", &o.text)?,
        };
        self.write(|tx| {
            item_by_id(&tx.tx, item_id)?;
            add_entry(tx, item_id, "seen", None, &json!(o))?;
            Ok(())
        })
    }

    /// Only the session on an item asks about it, as that is the one told the answer.
    pub fn ask(&mut self, item_id: i64, session: &str, a: NewAsk) -> Result<Ask> {
        let item_id = canonical(&self.conn, item_id)?;
        let question = short("question", &a.question)?;
        if question.is_empty() {
            return Err(Error::BadRequest("the question is empty".into()));
        }
        if a.options.len() > 9 {
            return Err(Error::BadRequest("at most 9 options".into()));
        }
        let options = (a.options.iter())
            .map(|o| short("option", o))
            .collect::<Result<Vec<_>>>()?;
        let default = a.default.map(|d| pick(&options, &d));
        self.write(|tx| {
            let item = item_by_id(&tx.tx, item_id)?;
            if claims(&tx.tx)?
                .get(&item_id)
                .is_none_or(|c| c.session != session)
            {
                return Err(Error::Conflict(format!(
                    "this session hasn't claimed {}; `brd claim` it first, or the answer won't reach you",
                    called(&item)
                )));
            }
            let body = json!({"question": question, "options": options, "default": default});
            let id = add_entry(tx, item_id, "ask", None, &body)?;
            ask_by_id(&tx.tx, id)
        })
    }

    /// Answer with an option's number, or in words.
    pub fn answer(&mut self, ask_id: i64, text: &str) -> Result<Ask> {
        self.write(|tx| {
            let ask = ask_by_id(&tx.tx, ask_id)?;
            if let Some(a) = &ask.answer {
                return Err(Error::Conflict(format!(
                    "ask {ask_id} was already answered: {a}"
                )));
            }
            let answer = pick(&ask.options, &short("answer", text)?);
            if answer.is_empty() {
                return Err(Error::BadRequest("the answer is empty".into()));
            }
            add_entry(
                tx,
                ask.item_id,
                "answer",
                Some(ask_id),
                &json!({"answer": answer}),
            )?;
            if is_you(tx.actor) {
                let item = canonical(&tx.tx, ask.item_id)?;
                let text = format!("answered \"{}\": {answer}", ask.question);
                add_event(&tx.tx, item, tx.actor, &text)?;
            }
            ask_by_id(&tx.tx, ask_id)
        })
    }

    // ---- writes to a source ----

    /// Queue a write to the item's ticket. A queued write to the same field is replaced; one that
    /// changes nothing is not queued.
    pub fn enqueue(&mut self, item_id: i64, write: Write) -> Result<Option<Op>> {
        self.enqueue_over(item_id, write, None)
    }

    /// `over` is what the field must still hold, when that isn't simply what it holds now.
    fn enqueue_over(
        &mut self,
        item_id: i64,
        write: Write,
        over: Option<Write>,
    ) -> Result<Option<Op>> {
        let item_id = canonical(&self.conn, item_id)?;
        if let Write::Comment(t) = &write
            && t.trim().is_empty()
        {
            return Err(Error::BadRequest("the comment is empty".into()));
        }
        if write.reverse().is_some() {
            return Err(Error::BadRequest(format!(
                "a {} is written on a PR",
                write.field()
            )));
        }
        self.write(|tx| {
            let item = item_by_id(&tx.tx, item_id)?;
            if matches!(write, Write::Create(_)) {
                let made: bool = tx.tx.query_row(
                    "SELECT EXISTS (SELECT 1 FROM ops WHERE item_id = ?1 AND target IS NULL
                                    AND state != 'dropped')",
                    [item_id],
                    |r| r.get(0),
                )?;
                if item.ticket.is_some() || made {
                    return Err(Error::Conflict(format!(
                        "{} already has a ticket, or a create to retry or drop",
                        called(&item)
                    )));
                }
                return insert_op(tx, item_id, None, &write, None).map(Some);
            }
            // The target is fixed here: the item may stand for another ticket by the time it is sent.
            let Some(key) = item.ticket.clone() else {
                return Err(Error::BadRequest(format!(
                    "{} has no ticket to write to",
                    called(&item)
                )));
            };
            let now = match remote(&tx.tx, &ticket_key(&key))? {
                Some(Remote::Ticket(t)) => write.current(&t),
                _ => None,
            };
            if matches!(write, Write::Comment(_)) {
                return insert_op(tx, item_id, Some(&key), &write, None).map(Some);
            }
            let live = ops_on(&tx.tx, &key)?;
            let same = |o: &&Op| o.write.field() == write.field();
            for o in live.iter().filter(same) {
                if matches!(o.state, OpState::Queued | OpState::Failed) {
                    set_op(&tx.tx, o.id, OpState::Dropped, None)?;
                }
            }
            // A write still on its way is what this one starts from.
            let sending = (live.iter().rev())
                .find(|o| same(o) && o.state == OpState::Sending)
                .map(|o| o.write.clone());
            let prior = over.or(sending).or(now);
            if prior.as_ref() == Some(&write) {
                return Ok(None);
            }
            insert_op(tx, item_id, Some(&key), &write, prior.as_ref()).map(Some)
        })
    }

    /// Put a label on one of the item's PRs or make it a draft, or take that back.
    pub fn enqueue_on_pr(&mut self, item_id: i64, pr: &str, write: Write) -> Result<Option<Op>> {
        // Asked of GitHub even when the PR as last read already says so. Only a write that
        // changed something can be undone, and what it changed was the opposite.
        let Some(prior) = write.reverse() else {
            let what = write.field();
            return Err(Error::BadRequest(format!("a {what} isn't written on a PR")));
        };
        let item_id = canonical(&self.conn, item_id)?;
        self.write(|tx| {
            if !matches!(remote(&tx.tx, pr)?, Some(Remote::Pr(_))) {
                return Err(Error::NotFound(format!("no PR {pr} here")));
            }
            let same = |o: &Op| o.write == write || o.write == prior;
            let live: Vec<Op> = ops_on(&tx.tx, pr)?.into_iter().filter(same).collect();
            for o in &live {
                if matches!(o.state, OpState::Queued | OpState::Failed) {
                    set_op(&tx.tx, o.id, OpState::Dropped, None)?;
                }
            }
            insert_op(tx, item_id, Some(pr), &write, Some(&prior)).map(Some)
        })
    }

    /// A PR as last read, by `PrId::key`.
    pub fn pr(&self, key: &str) -> Result<Option<Pr>> {
        Ok(match remote(&self.conn, key)? {
            Some(Remote::Pr(p)) => Some(p),
            _ => None,
        })
    }

    pub fn op(&self, id: i64) -> Result<Op> {
        op_by_id(&self.conn, id)
    }

    pub fn has_ops(&self) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM ops WHERE state IN ('queued', 'sending'))",
            [],
            |r| r.get(0),
        )?)
    }

    /// The file whose lock a sender holds; none for a database in memory.
    pub fn sender_lock(&self) -> Result<Option<File>> {
        let open = |p: &PathBuf| {
            let p = p.with_extension("sending");
            let f = File::options().create(true).append(true).open(&p);
            f.map_err(|e| Error::BadRequest(format!("cannot open {}: {e}", p.display())))
        };
        self.path.as_ref().map(open).transpose()
    }

    /// Take the oldest queued op. Only for the holder of the sender lock, like the rest of sending.
    pub fn next_op(&mut self) -> Result<Option<Op>> {
        self.write(|tx| {
            let id: Option<i64> =
                tx.tx
                    .query_row("SELECT MIN(id) FROM ops WHERE state = 'queued'", [], |r| {
                        r.get(0)
                    })?;
            let Some(id) = id else { return Ok(None) };
            tx.tx.execute(
                "UPDATE ops SET state = 'sending', tries = tries + 1 WHERE id = ?1",
                [id],
            )?;
            Ok(Some(op_by_id(&tx.tx, id)?))
        })
    }

    pub fn sending_ops(&self) -> Result<Vec<Op>> {
        ops_where(&self.conn, "state = 'sending' AND ?1 > 0", 1)
    }

    /// Record how an attempt ended. A confirmed write updates the cached ticket, which is news to
    /// you only when an agent made it.
    pub fn finish_op(
        &mut self,
        op: &Op,
        result: std::result::Result<OpDone, String>,
    ) -> Result<()> {
        let news = !is_you(&op.actor);
        self.write_as(&op.actor, |tx| {
            let done = match result {
                Err(e) => return set_op(&tx.tx, op.id, OpState::Failed, Some(&e)),
                Ok(d) => d,
            };
            set_op(&tx.tx, op.id, OpState::Done, None)?;
            match done {
                OpDone::Created(t) => {
                    let item = item_by_id(&tx.tx, canonical(&tx.tx, op.item_id)?)?;
                    let board = board_by_id(&tx.tx, item.board_id)?;
                    save_ticket(&tx.tx, &t, news)?;
                    note_push(&tx.tx, op)?;
                    if board.sources.synced() {
                        // A sync may have seen the ticket first and made an item for it.
                        let twin = (board_items(&tx.tx, board.id)?.into_iter())
                            .find(|i| i.id != item.id && i.ticket.as_ref() == Some(&t.key));
                        if let Some(twin) = twin {
                            retire(tx, twin.id, item.id)?;
                        }
                        let next = ItemState {
                            ticket: Some(t.key.clone()),
                            ..ItemState::of(&item)
                        };
                        revise_item(tx, &item, &next)?;
                    } else if !item.links.iter().any(|l| l.url == t.url) {
                        add_link(tx, item.id, &t.url, None)?;
                    }
                }
                OpDone::OnPr(p, ours) => {
                    if !ours {
                        tx.tx
                            .execute("UPDATE ops SET prior = NULL WHERE id = ?1", [op.id])?;
                    }
                    save_remote(&tx.tx, &Remote::Pr(p), news)?;
                }
                OpDone::Already(t) => {
                    // Someone else made this change, so it isn't ours to undo.
                    tx.tx
                        .execute("UPDATE ops SET prior = NULL WHERE id = ?1", [op.id])?;
                    note_push(&tx.tx, op)?;
                    save_ticket(&tx.tx, &t, true)?;
                }
                OpDone::Wrote(t) => {
                    note_push(&tx.tx, op)?;
                    let holds = item_by_id(&tx.tx, op.item_id)?.ticket == op.target;
                    // You closed it, so nothing is left to tell anyone.
                    if let Write::Status(to) = &op.write
                        && to.closed()
                        && is_you(&op.actor)
                        && holds
                    {
                        untell(&tx.tx, op.item_id)?;
                    }
                    save_ticket(&tx.tx, &t, news)?;
                }
            }
            let item = item_by_id(&tx.tx, canonical(&tx.tx, op.item_id)?)?;
            let board = board_by_id(&tx.tx, item.board_id)?;
            unhide_ended(tx, &board)
        })
    }

    pub fn retry_op(&mut self, id: i64) -> Result<Op> {
        self.write(|tx| {
            let op = op_by_id(&tx.tx, id)?;
            if op.state != OpState::Failed {
                return Err(Error::Conflict(format!("op {id} hasn't failed")));
            }
            if matches!(op.write, Write::Description(_)) {
                return Err(Error::Conflict(
                    "look at the difference and push the description again".into(),
                ));
            }
            // Start from what the ticket holds now: the failure showed you that.
            if let Some(key) = &op.target
                && op.write.reverse().is_none()
                && let Some(Remote::Ticket(t)) = remote(&tx.tx, &ticket_key(key))?
            {
                tx.tx.execute(
                    "UPDATE ops SET prior = ?2 WHERE id = ?1",
                    params![id, op.write.current(&t).map(|p| json!(p).to_string())],
                )?;
            }
            set_op(&tx.tx, id, OpState::Queued, None)?;
            op_by_id(&tx.tx, id)
        })
    }

    pub fn drop_op(&mut self, id: i64) -> Result<()> {
        self.write(|tx| {
            let op = op_by_id(&tx.tx, id)?;
            if !matches!(op.state, OpState::Failed | OpState::Queued) {
                return Err(Error::Conflict(format!("op {id} is already on its way")));
            }
            set_op(&tx.tx, id, OpState::Dropped, None)
        })
    }

    /// Put back what a write replaced: unsent, it is dropped; sent, the reverse is queued.
    pub fn undo_op(&mut self, id: i64) -> Result<Option<Op>> {
        let op = self.op(id)?;
        let undone = self.put_back(op.clone())?;
        if let (Some(back), Some(pr)) = (op.write.reverse(), &op.target)
            && op.state != OpState::Failed
            && let Some(p) = self.pr(pr)?
        {
            self.did_to_prs(op.item_id, &[(p.id(), back)])?;
        }
        Ok(undone)
    }

    /// Note which PRs you said are ready for approval, or no longer. Leaving draft says so only in some
    /// repos; elsewhere nothing follows from it.
    pub fn did_to_prs(&mut self, item_id: i64, wrote: &[(PrId, Write)]) -> Result<()> {
        let rules = self.rules(&self.board_of(&self.item(item_id)?)?)?;
        for on in [true, false] {
            let says = |(p, w): &&(PrId, Write)| match w {
                Write::Label(l) => l.on == on,
                Write::Draft(d) => *d != on && rules.shows(&p.repo) == Some(Shows::OutOfDraft),
                _ => false,
            };
            let prs: Vec<String> = (wrote.iter().filter(says))
                .map(|(p, _)| p.short())
                .collect();
            if !prs.is_empty() {
                let not = if on { "" } else { "no longer " };
                let what = format!("marked {} {not}ready for approval", prs.join(", "));
                self.did(item_id, &what)?;
            }
        }
        Ok(())
    }

    fn put_back(&mut self, op: Op) -> Result<Option<Op>> {
        let id = op.id;
        match op.state {
            OpState::Queued | OpState::Failed => {
                self.drop_op(id)?;
                Ok(None)
            }
            OpState::Sending | OpState::Dropped => {
                Err(Error::Conflict(format!("op {id} has nothing to undo")))
            }
            OpState::Done => match op.from {
                // Only over the value this op wrote: a later change isn't this one's to undo.
                // brd reads descriptions as markdown, which can't hold all of what was there.
                Some(Write::Description(_)) => Err(Error::Conflict(
                    "a description isn't put back from here: restore it from the ticket's history in Jira"
                        .into(),
                )),
                Some(from) if from.reverse().is_some() => {
                    let pr = op.target.expect("it was written on a PR");
                    self.enqueue_on_pr(op.item_id, &pr, from)
                }
                Some(from) => {
                    if self.item(op.item_id)?.ticket != op.target {
                        return Err(Error::Conflict("the item has another ticket now".into()));
                    }
                    self.enqueue_over(op.item_id, from, Some(op.write))
                },
                None => Err(Error::Conflict(
                    "nothing to undo: it only added, or the ticket already said so".into(),
                )),
            },
        }
    }

    /// Update the cache with a ticket just read directly.
    pub fn learn(&mut self, t: Ticket) -> Result<()> {
        self.write(|tx| save_ticket(&tx.tx, &t, true))
    }

    /// Update the cache with a doc brd just edited.
    pub fn learn_doc(&mut self, d: Doc) -> Result<()> {
        self.write(|tx| save_remote(&tx.tx, &Remote::Doc(d), false))
    }

    // ---- sync ----

    pub fn me(&self) -> Result<Me> {
        me(&self.conn)
    }

    /// The docs as last read, by path.
    pub fn docs(&self, root: &str) -> Result<Vec<Doc>> {
        let mut out: Vec<Doc> = remotes(&self.conn)?
            .into_values()
            .filter_map(|r| match r {
                Remote::Doc(d) if d.root == root => Some(d),
                _ => None,
            })
            .collect();
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    /// What the board's items refer to, for the next pass to look up.
    pub fn wanted(&self, board: &Board) -> Result<Wanted> {
        let mut w = Wanted {
            me: self.me()?,
            ..Default::default()
        };
        let (recent, long) = (ago(30 * 86400), ago(90 * 86400));
        // Each issue is a request of its own, and a few minutes make no difference.
        let sentry_due: bool = self.conn.query_row(
            "SELECT NOT EXISTS (SELECT 1 FROM source_state
                                WHERE board_id = ?1 AND source = 'sentry' AND error IS NULL AND at > ?2)",
            params![board.id, ago(300)],
            |r| r.get(0),
        )?;
        for item in board_items(&self.conn, board.id)? {
            let over = item.closed.is_some();
            // Whether it fires again matters for longer than how its PR is doing.
            for l in (item.links.iter())
                .filter(|_| sentry_due && !(over && item.updated_at < long))
                .filter(|l| l.kind == "sentry" && str_field(&l.reference, "resource") == "issue")
            {
                w.sentry
                    .push((str_field(&l.reference, "id").into(), l.url.clone()));
            }
            if over && item.updated_at < recent {
                continue;
            }
            w.tickets.extend(item.ticket.clone());
            for l in &item.links {
                match l.kind.as_str() {
                    "jira" => _ = w.tickets.insert(str_field(&l.reference, "key").into()),
                    "github_pr" => w.prs.extend(derive::link_pr(l)),
                    _ => {}
                }
            }
        }
        for r in remotes(&self.conn)?.values() {
            if let Remote::Pr(p) = r {
                w.known
                    .insert(p.id().key(), (p.updated_at.clone(), p.state.live()));
                if p.state.live() {
                    w.prs.insert(p.id());
                }
            }
        }
        Ok(w)
    }

    /// Store what a pass brought back, and bring the board's items in line with it.
    pub fn apply(&mut self, board: &Board, f: Fetched) -> Result<()> {
        self.write_as("sync", |tx| {
            let before = claimed_rows(&tx.tx)?;
            let c = &tx.tx;
            for (source, error) in &f.states {
                c.execute(
                    "INSERT INTO source_state (board_id, source, at, error)
                     VALUES (?1, ?2, CASE WHEN ?4 IS NULL THEN ?3 END, ?4)
                     ON CONFLICT (board_id, source) DO UPDATE SET
                       at = COALESCE(excluded.at, at), error = excluded.error",
                    params![board.id, source, now(), error],
                )?;
            }
            if let Some(p) = &f.me.jira {
                set_me(c, "jira", &p.id, &p.name)?;
            }
            if let Some(l) = &f.me.github {
                set_me(c, "github", l, l)?;
            }

            for t in f.tickets.iter().flatten() {
                save_ticket(c, t, true)?;
            }
            for k in &f.missing {
                c.execute("DELETE FROM remotes WHERE key = ?1", [ticket_key(k)])?;
            }
            for r in &f.referred {
                match r {
                    Remote::Ticket(t) => save_ticket(c, t, true)?,
                    // Fetched before what brd has written on it since.
                    Remote::Pr(p)
                        if matches!(remote(c, &p.id().key())?,
                            Some(Remote::Pr(old)) if old.updated_at > p.updated_at) => {}
                    // GitHub is still working out whether it conflicts: what was known stands.
                    Remote::Pr(p) if f.unsure.contains(&p.id()) => {
                        let mut p = p.clone();
                        if let Some(Remote::Pr(old)) = remote(c, &p.id().key())? {
                            p.conflict = old.conflict;
                        }
                        save_remote(c, &Remote::Pr(p), true)?;
                    }
                    r => save_remote(c, r, true)?,
                }
            }
            if let Some((root, Tracks { text, docs, .. })) = &f.docs {
                c.execute(
                    "INSERT INTO rules (root, text) VALUES (?1, ?2)
                     ON CONFLICT (root) DO UPDATE SET text = excluded.text",
                    [root, text],
                )?;
                let prefix = doc_key(root, "");
                let keep: HashSet<String> = docs.iter().map(|d| doc_key(root, &d.name)).collect();
                for key in remotes(c)?.into_keys() {
                    if key.starts_with(&prefix) && !keep.contains(&key) {
                        c.execute("DELETE FROM remotes WHERE key = ?1", [&key])?;
                    }
                }
                for d in docs {
                    save_remote(c, &Remote::Doc(d.clone()), true)?;
                }
            }
            for (source, signals) in &f.signals {
                let prefix = format!("signal:{}/", signal_source(&board.slug, source));
                let signals: Vec<Signal> = (signals.iter().cloned())
                    .map(|s| Signal {
                        source: signal_source(&board.slug, source),
                        ..s
                    })
                    .collect();
                let keep: HashSet<String> =
                    (signals.iter().map(|s| Remote::Signal(s.clone()).key())).collect();
                for key in remotes(c)?.into_keys() {
                    if key.starts_with(&prefix) && !keep.contains(&key) {
                        c.execute("DELETE FROM remotes WHERE key = ?1", [&key])?;
                    }
                }
                for s in signals {
                    save_remote(c, &Remote::Signal(s), true)?;
                }
            }
            if board.sources.synced() {
                join(tx, board, &f)?;
            }
            for after in claimed_rows(&tx.tx)? {
                let was = before.iter().find(|r| r.id == after.id);
                if let Some(text) = was.and_then(|was| events::news(was, &after)) {
                    add_event(&tx.tx, after.id, "github", &text)?;
                }
            }
            unhide_ended(tx, board)
        })
    }

    // ---- the derived view ----

    pub fn view(&self, slug: &str, all: bool) -> Result<BoardView> {
        let board = self.filled(find_board(&self.conn, slug)?)?;
        let mut rows = self.rows(&board)?;
        if !all {
            rows.retain(|r| !r.over());
        }
        let me = self.me()?;
        let mut people: Vec<Person> = vec![];
        for p in rows.iter().filter_map(|r| r.assignee.clone()) {
            if !people.contains(&p) && me.jira.as_ref() != Some(&p) {
                people.push(p);
            }
        }
        people.sort_by(|a, b| a.name.cmp(&b.name));
        people.splice(0..0, me.jira);
        let mut stmt = self.conn.prepare(
            "SELECT source, at, error FROM source_state WHERE board_id = ?1 ORDER BY source",
        )?;
        let sync = stmt
            .query_map([board.id], |r| {
                Ok(SourceState {
                    source: r.get(0)?,
                    at: r.get(1)?,
                    error: r.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(BoardView {
            board,
            rows,
            sync,
            people,
        })
    }

    pub fn summaries(&self) -> Result<Vec<BoardSummary>> {
        self.list_boards(false)?
            .into_iter()
            .map(|board| {
                let rows = self.rows(&board)?;
                let n = |f: fn(&Row) -> bool| rows.iter().filter(|r| f(r)).count() as u32;
                Ok(BoardSummary {
                    open: n(|r| {
                        !r.epic()
                            && !matches!(r.status, Status::Idea | Status::Hidden | Status::Closed)
                    }),
                    ideas: n(|r| r.status == Status::Idea),
                    questions: n(|r| r.is(Is::Question)),
                    board,
                })
            })
            .collect()
    }

    pub fn row(&self, id: i64) -> Result<Row> {
        row(&self.conn, id)
    }

    /// Every item of the board by status, the last changed first.
    pub fn rows(&self, board: &Board) -> Result<Vec<Row>> {
        derive(&self.conn, board, None)
    }

    pub fn detail(&self, id: i64) -> Result<Detail> {
        let id = canonical(&self.conn, id)?;
        let row = self.row(id)?;
        let item = self.item(id)?;
        let board = self.board_of(&item)?;
        let ticket = match &item.ticket {
            Some(k) => match remote(&self.conn, &ticket_key(k))? {
                Some(Remote::Ticket(t)) => Some(t),
                _ => None,
            },
            None => None,
        };
        let doc = match (&item.doc, &board.sources.docs) {
            (Some(n), Some(src)) => match remote(&self.conn, &doc_key(&src.root, n))? {
                Some(Remote::Doc(d)) => Some(d),
                _ => None,
            },
            _ => None,
        };
        let projection = match (&doc, &ticket) {
            (Some(d), Some(t)) => {
                let last = pushes(&self.conn)?.remove(&id);
                Some(Projection {
                    want: project(d),
                    have: t.description.clone(),
                    edited: derive::edited(t, last.as_ref()),
                    unpushed: d.unpushed(),
                })
            }
            _ => None,
        };
        let mut keys: Vec<(String, String)> =
            (row.prs.iter().map(|p| (p.pr.id().key(), p.pr.id().short()))).collect();
        keys.extend(item.ticket.iter().map(|k| (ticket_key(k), k.clone())));
        keys.extend(
            doc.iter()
                .map(|d| (doc_key(&d.root, &d.name), d.name.clone())),
        );
        Ok(Detail {
            activity: self.activity(id, &keys)?,
            description: ticket
                .as_ref()
                .map(|t| t.description.clone())
                .unwrap_or_default(),
            comments: ticket.map(|t| t.comments).unwrap_or_default(),
            judgings: self.judgings(Some(id))?,
            row,
            doc,
            projection,
        })
    }

    /// Local history of an item and changes at its `(key, name)` sources, newest first.
    fn activity(&self, id: i64, keys: &[(String, String)]) -> Result<Vec<Activity>> {
        let mut out = item_history(&self.conn, id)?;
        let mut stmt = self
            .conn
            .prepare("SELECT at, changes FROM remote_revs WHERE key = ?1")?;
        for (key, name) in keys {
            let source = key.split(':').next().unwrap_or_default();
            for r in stmt.query_map([key], |r| Ok((r.get::<_, String>(0)?, json_col(r, 1)?)))? {
                let (at, changes) = r?;
                out.push(Activity {
                    at,
                    by: source.into(),
                    on: name.clone(),
                    changes,
                });
            }
        }
        // Gathered oldest first: reversed, so changes within a millisecond keep their order.
        out.reverse();
        out.sort_by(|a, b| b.at.cmp(&a.at));
        out.truncate(200);
        Ok(out)
    }

    /// Items a reference could mean, on one board or on any: an id, a ticket key, a doc's name,
    /// `repo#n`, or a branch.
    /// The item that goes by this number, deleted or not.
    pub fn numbered(&self, n: i64) -> Result<i64> {
        self.conn
            .query_row("SELECT id FROM items WHERE number = ?1", [n], |r| r.get(0))
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("no item #{n}")))
    }

    pub fn find(&self, board: Option<&Board>, reference: &str) -> Result<Vec<i64>> {
        let r = reference.trim();
        if let Ok(n) = r.trim_start_matches('#').parse::<i64>() {
            let id = self.numbered(n)?;
            let id = aliases(&self.conn)?
                .iter()
                .find(|a| a.0 == id)
                .map_or(id, |a| a.1);
            return Ok(vec![item_by_id(&self.conn, id)?.id]);
        }
        let name = r.rsplit('/').next().unwrap_or(r).trim_end_matches(".md");
        let mut out = vec![];
        for b in self.list_boards(false)? {
            if board.is_some_and(|x| x.id != b.id) {
                continue;
            }
            for row in self.rows(&b)? {
                let item = self.item(row.id)?;
                let hit = item
                    .ticket
                    .as_deref()
                    .is_some_and(|k| k.eq_ignore_ascii_case(r))
                    || item.doc.as_deref() == Some(name)
                    || row.prs.iter().any(|p| {
                        p.pr.id().short() == name || (p.pr.head == r && p.pr.state.live())
                    })
                    || item.links.iter().any(|l| {
                        l.short_text().eq_ignore_ascii_case(r)
                            && matches!(l.kind.as_str(), "jira" | "github_pr" | "sentry")
                    });
                if hit {
                    out.push(row.id);
                }
            }
        }
        Ok(out)
    }
}

pub enum OpDone {
    /// The ticket as it reads after the write.
    Wrote(Ticket),
    /// It already held the value; nothing was written.
    Already(Ticket),
    Created(Ticket),
    /// The PR as it reads now, and whether that is this op's doing.
    OnPr(Pr, bool),
}

/// Bring a synced board's items in line with its docs, tickets and PRs.
/// The one ticket that an item from before the board had sources links, which it stands for.
fn adopts(board: &Board, i: &Item) -> Option<String> {
    let site = board.sources.jira.as_ref().map(|j| j.site.as_str());
    let mut keys =
        (i.links.iter()).filter(|l| l.kind == "jira" && l.reference["site"].as_str() == site);
    match (keys.next(), keys.next()) {
        (Some(l), None) => Some(str_field(&l.reference, "key").into()),
        _ => None,
    }
}

/// None are read yet, or the board has no docs: no checks.
fn rules(c: &Connection, board: &Board) -> Result<Rules> {
    let Some(d) = &board.sources.docs else {
        return Ok(Rules::default());
    };
    let text: Option<String> = c
        .query_row("SELECT text FROM rules WHERE root = ?1", [&d.root], |r| {
            r.get(0)
        })
        .optional()?;
    // Valid when stored, though perhaps not to this version: the next read brings them again.
    Ok(text.and_then(|t| docs::rules(&t).ok()).unwrap_or_default())
}

fn join(tx: &mut Tx, board: &Board, f: &Fetched) -> Result<()> {
    let mut items = board_items(&tx.tx, board.id)?;
    // An item from before the board had sources stands for the one ticket it links.
    for i in &mut items {
        if i.ticket.is_none() && i.doc.is_none() && i.pr.is_none() {
            i.ticket = adopts(board, i);
        }
    }
    let find = |items: &[Item], f: &dyn Fn(&Item) -> bool| items.iter().position(f);

    let docs = f.docs.iter().flat_map(|(_, t)| &t.docs);
    // Two docs naming one ticket: the one that has it keeps it, and the other shows the clash.
    let mut owner: HashMap<&str, &str> = HashMap::new();
    for d in docs.clone() {
        if let Some(k) = d.ticket.as_deref() {
            let has = items.iter().any(|i| {
                i.ticket.as_deref() == Some(k) && i.doc.as_deref() == Some(d.name.as_str())
            });
            if has || !owner.contains_key(k) {
                owner.insert(k, &d.name);
            }
        }
    }
    // Docs that are gone let go of their tickets.
    if let Some((_, Tracks { docs, .. })) = &f.docs {
        for i in &mut items {
            let gone = |n: &String| !docs.iter().any(|d| d.name == *n);
            if i.ticket.is_some() && i.doc.as_ref().is_some_and(gone) {
                i.doc = None;
            }
        }
    }
    // What the docs say now decides which ticket each item has; then only an item that is just a
    // ticket can be the same work as a doc's.
    for i in &mut items {
        if let Some(d) = docs.clone().find(|d| i.doc.as_ref() == Some(&d.name)) {
            i.ticket =
                (d.ticket.clone()).filter(|k| owner.get(k.as_str()) == Some(&d.name.as_str()));
        }
    }
    for d in docs {
        let names = (d.ticket.as_ref()).filter(|k| owner.get(k.as_str()) == Some(&d.name.as_str()));
        let by_doc = find(&items, &|i| i.doc.as_deref() == Some(&d.name));
        let by_ticket = names.and_then(|k| {
            find(&items, &|i| {
                i.doc.is_none() && i.ticket.as_deref() == Some(k)
            })
        });
        let at = match (by_doc, by_ticket) {
            // The doc and its ticket were two items until the doc named the ticket.
            (Some(a), Some(b)) if a != b => {
                retire(tx, items[a].id, items[b].id)?;
                items[b].doc = Some(d.name.clone());
                items[b].waiting = items[b].waiting.take().or(items[a].waiting.take());
                items[b].hidden |= items[a].hidden;
                items.remove(a);
                continue;
            }
            (a, b) => a.or(b),
        };
        match at {
            Some(n) => {
                items[n].doc = Some(d.name.clone());
                // The doc says which ticket is its own, also when it no longer names one.
                items[n].ticket = names.cloned();
            }
            None => items.push(new_item(
                d.title.clone(),
                names.cloned(),
                Some(d.name.clone()),
                None,
            )),
        }
    }
    for t in f.tickets.iter().flatten() {
        if find(&items, &|i| i.ticket.as_deref() == Some(&t.key)).is_none() {
            items.push(new_item(t.title.clone(), Some(t.key.clone()), None, None));
        }
    }
    // Open PRs of yours that belong to nothing are work too.
    let all = remotes(&tx.tx)?;
    let me = me(&tx.tx)?;
    let now = now();
    let mut world = World::new(&me, true, all.values(), &now);
    world.rules = rules(&tx.tx, board)?;
    let claimed: HashSet<String> = (items.iter())
        .flat_map(|i| i.links.iter().filter_map(derive::link_pr))
        .chain(world.docs.values().flat_map(|d| d.prs.iter().cloned()))
        .map(|p| p.key())
        .collect();
    // An item of another board that links a PR has it.
    let mut elsewhere: HashMap<String, i64> = HashMap::new();
    let others: Vec<i64> = (tx.tx)
        .prepare("SELECT id FROM boards WHERE id <> ?1")?
        .query_map([board.id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for b in others {
        for i in board_items(&tx.tx, b)? {
            let prs = i.links.iter().filter_map(derive::link_pr);
            elsewhere.extend(prs.map(|p| (p.key(), i.id)));
        }
    }
    // A PR that was an item of its own may have been given its ticket since.
    let mut n = 0;
    while n < items.len() {
        let pr = (world.prs.iter())
            .find(|p| items[n].ticket.is_none() && items[n].pr.as_ref() == Some(&p.id().key()));
        let of = pr.and_then(|p| {
            let key = world.ticket_of(p);
            let doc = (world.docs.values()).find(|d| d.prs.contains(&p.id()));
            items.iter().find(|i| {
                (key.is_some() && i.ticket == key)
                    || doc.is_some_and(|d| i.doc.as_ref() == Some(&d.name))
            })
        });
        let there = (items[n].pr.as_ref())
            .filter(|_| items[n].ticket.is_none() && items[n].doc.is_none())
            .and_then(|k| elsewhere.get(k).copied());
        match of.map(|i| i.id).or(there) {
            Some(into) if into != 0 => {
                retire(tx, items[n].id, into)?;
                items.remove(n);
            }
            _ => n += 1,
        }
    }
    if let Some(src) = &board.sources.github {
        // One left untouched this long isn't being worked on.
        let recent = ago(30 * 86400);
        for p in &world.prs {
            let root = world.root(p);
            let key = root.id().key();
            if p.state.live()
                && src.repos.contains(&p.repo)
                && p.updated_at > recent
                // Yours, or someone else's that waits on your review.
                && me.github.as_ref().is_some_and(|m| *m == p.author || p.requested.contains(m))
                && world.ticket_of(p).is_none()
                && !claimed.contains(&key)
                && !claimed.contains(&p.id().key())
                && !elsewhere.contains_key(&key)
                && !elsewhere.contains_key(&p.id().key())
                && find(&items, &|i| i.pr.as_deref() == Some(&key)).is_none()
            {
                items.push(new_item(root.title.clone(), None, None, Some(key)));
            }
        }
    }
    for i in items {
        let state = ItemState::of(&i);
        if i.id == 0 {
            insert_item(tx, board.id, &state)?;
        } else {
            let cur = item_by_id(&tx.tx, i.id)?;
            revise_item(tx, &cur, &state)?;
        }
    }
    Ok(())
}

/// The board's sources as last read, for deriving from.
fn with_world<T>(c: &Connection, board: &Board, f: impl FnOnce(&World) -> Result<T>) -> Result<T> {
    let (me, now) = (me(c)?, now());
    let remotes = remotes(c)?;
    let synced = board.sources.synced();
    let root = board.sources.docs.as_ref().map(|d| d.root.as_str());
    let ours = remotes.values().filter(|r| match r {
        Remote::Doc(d) => Some(d.root.as_str()) == root,
        Remote::Signal(s) => {
            (board.sources.exec.iter()).any(|e| s.source == signal_source(&board.slug, &e.name))
        }
        _ => true,
    });
    let mut world = World::new(&me, synced, ours, &now);
    world.rules = rules(c, board)?;
    world.progress = progress(c)?;
    world.jira_read = c.query_row(
        "SELECT EXISTS (SELECT 1 FROM source_state
                            WHERE board_id = ?1 AND source = 'jira' AND at IS NOT NULL)",
        [board.id],
        |r| r.get(0),
    )?;
    f(&world)
}

fn row(c: &Connection, id: i64) -> Result<Row> {
    let id = canonical(c, id)?;
    let item = item_by_id(c, id)?;
    let board = board_by_id(c, item.board_id)?;
    (derive(c, &board, Some(&item))?.pop())
        .ok_or_else(|| Error::NotFound(format!("item #{id} not found")))
}

fn derive(c: &Connection, board: &Board, only: Option<&Item>) -> Result<Vec<Row>> {
    with_world(c, board, |world| {
        let started: HashSet<&str> = (world.tickets.values())
            .filter(|t| !matches!(t.phase, Phase::Todo | Phase::Wont))
            .filter_map(|t| t.parent.as_ref().map(|p| p.key.as_str()))
            .collect();
        let mut locals = locals(c)?;
        let items = match only {
            Some(i) => vec![i.clone()],
            None => board_items(c, board.id)?,
        };
        let mut rows: Vec<Row> = items
            .iter()
            .map(|i| {
                let kids = i.ticket.as_deref().is_some_and(|k| started.contains(k));
                world.row(i, locals.remove(&i.id).unwrap_or_default(), kids)
            })
            .collect();
        rows.sort_by(|a, b| {
            let priority = |r: &Row| r.priority.unwrap_or(Priority::Medium);
            (a.status.cmp(&b.status))
                .then_with(|| b.updated_at.cmp(&a.updated_at))
                .then_with(|| priority(a).cmp(&priority(b)))
        });
        Ok(rows)
    })
}

/// Hiding lasts until the item has ended, so that opened again it is back in sight.
fn unhide_ended(tx: &mut Tx, board: &Board) -> Result<()> {
    let mut items = board_items(&tx.tx, board.id)?;
    items.retain(|i| i.hidden);
    if items.is_empty() {
        return Ok(());
    }
    with_world(&tx.tx, board, |w| {
        items.retain(|i| w.ended(i));
        Ok(())
    })?;
    for i in items {
        let next = ItemState {
            hidden: false,
            ..ItemState::of(&i)
        };
        revise_item(tx, &i, &next)?;
    }
    Ok(())
}

/// `from` turned out to be the same work as `into`: it goes, and what was said on it shows there.
fn retire(tx: &mut Tx, from: i64, into: i64) -> Result<()> {
    let cur = item_by_id(&tx.tx, from)?;
    let gone = ItemState {
        deleted: true,
        ticket: None,
        doc: None,
        pr: None,
        ..ItemState::of(&cur)
    };
    revise_item(tx, &cur, &gone)?;
    for l in &cur.links {
        match add_link(tx, into, &l.url, l.label.clone()) {
            // It has that one, perhaps written differently.
            Ok(_) | Err(Error::Conflict(_)) => {}
            Err(e) => return Err(e),
        }
    }
    // What isn't history moves; where both have it, the kept item's stands.
    for table in ["claims", "pushes"] {
        tx.tx.execute(
            &format!("UPDATE OR IGNORE {table} SET item_id = ?2 WHERE item_id = ?1"),
            [from, into],
        )?;
        tx.tx
            .execute(&format!("DELETE FROM {table} WHERE item_id = ?1"), [from])?;
    }
    for table in ["ops", "events", "judgings"] {
        tx.tx.execute(
            &format!("UPDATE {table} SET item_id = ?2 WHERE item_id = ?1"),
            [from, into],
        )?;
    }
    tx.tx.execute(
        "UPDATE aliases SET into_id = ?2 WHERE into_id = ?1",
        [from, into],
    )?;
    tx.tx.execute(
        "INSERT INTO aliases (item_id, into_id) VALUES (?1, ?2)",
        [from, into],
    )?;
    Ok(())
}

fn new_item(
    title: String,
    ticket: Option<String>,
    doc: Option<String>,
    pr: Option<String>,
) -> Item {
    Item {
        id: 0,
        number: None,
        rev: 0,
        board_id: 0,
        title,
        brief: String::new(),
        waiting: None,
        closed: None,
        ticket,
        doc,
        pr,
        hidden: false,
        deleted: false,
        created_at: String::new(),
        updated_at: String::new(),
        updated_by: String::new(),
        links: vec![],
    }
}

// ---- migration ----

/// Copy the database aside. Called with the write lock held, so nothing is committed between the
/// copy and the migration; a second connection still reads what was committed before.
fn back_up(path: &Path, version: i64) -> Result<()> {
    let mut to = path.with_extension(format!("v{version}-backup.db"));
    if to.exists() {
        let at = chrono::Utc::now().format("%Y%m%dT%H%M%S");
        to = path.with_extension(format!("v{version}-backup-{at}.db"));
    }
    // Named as a backup only once it is whole.
    let part = path.with_extension(format!("backup-{}.part", std::process::id()));
    let _ = std::fs::remove_file(&part);
    Connection::open(path)?.execute("VACUUM INTO ?1", [part.to_string_lossy()])?;
    std::fs::rename(&part, &to)
        .map_err(|e| Error::BadRequest(format!("cannot back up to {}: {e}", to.display())))?;
    Ok(())
}

impl Tx<'_> {
    fn migrate(mut self, version: i64) -> Result<()> {
        for (n, sql) in [
            (1, include_str!("schema.sql")),
            (2, include_str!("schema_v2.sql")),
            (3, include_str!("schema_v3.sql")),
            (4, include_str!("schema_v4.sql")),
            (5, include_str!("schema_v5.sql")),
            (6, include_str!("schema_v6.sql")),
            (7, include_str!("schema_v7.sql")),
            (8, include_str!("schema_v8.sql")),
        ] {
            if version < n {
                self.tx
                    .execute_batch(&format!("{sql} PRAGMA user_version = {n};"))?;
            }
        }
        if version == 3 {
            columns_to_state(&mut self)?;
        }
        self.tx.commit()?;
        Ok(())
    }
}

/// v4 data step: a column says whether the item is closed or waiting, and its note how it ended.
fn columns_to_state(tx: &mut Tx) -> Result<()> {
    type Old = (i64, String, String, String);
    let old: Vec<Old> = tx
        .tx
        .prepare(
            "SELECT i.id, i.status, i.note, b.columns
             FROM item_current i JOIN board_current b ON b.id = i.board_id",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (id, status, note, columns) in old {
        let columns: Value = serde_json::from_str(&columns).unwrap_or_default();
        let hidden = (columns.as_array().into_iter().flatten())
            .any(|c| c["key"] == status.as_str() && c["hidden"] == true);
        let cur = item_by_id(&tx.tx, id)?;
        let mut next = ItemState::of(&cur);
        if hidden || status == "done" {
            let ticket = cur.links.iter().any(|l| l.kind == "jira");
            let outcome = outcome_of_note(&note, ticket);
            next.closed = Some(Closed {
                outcome,
                to: (outcome == Outcome::HandedOff).then(|| first_clause(&note)),
                at: Some(cur.updated_at.clone()),
            });
        } else if status == "waiting" {
            next.waiting = Some(Waiting {
                on: Some(first_clause(&note)).filter(|o| !o.is_empty()),
                until: None,
            });
        }
        // Written even when nothing else changes: it takes the note off the item.
        let txn = tx.txn()?;
        insert_item_rev(&tx.tx, id, cur.rev + 1, txn, &next)?;
    }
    Ok(())
}

fn first_clause(note: &str) -> String {
    let first = note.split([';', '\n']).next().unwrap_or("").trim();
    first.chars().take(80).collect()
}

fn outcome_of_note(note: &str, has_ticket: bool) -> Outcome {
    let n = note.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|w| n.contains(w));
    if has_ticket && says(&["recorded", "filed as"]) {
        Outcome::Recorded
    } else if says(&["won't do", "wont do", "won't fix"]) {
        Outcome::WontDo
    } else if says(&[
        "no action",
        "self-heal",
        "recovered",
        "nothing needed",
        "no user impact",
    ]) {
        Outcome::NoAction
    } else if n.starts_with("fix") || says(&["deployed", "corrected", "fixed by"]) {
        Outcome::Fixed
    } else if has_ticket && says(&["recorded", "filed", "pa-", "raises"]) {
        Outcome::Recorded
    } else if says(&["redirected", "outside", "handled by", "owners"]) {
        Outcome::HandedOff
    } else {
        Outcome::Answered
    }
}

// ---- helpers ----

const BOARD_COLS: &str = "id, rev, slug, name, sources, archived, updated_at";
const ITEM_COLS: &str = "id, rev, board_id, title, description, waiting, closed, ticket, doc, pr, \
     deleted, created_at, updated_at, updated_by, number, hidden";
const LINK_COLS: &str = "id, item_id, rev, kind, ref, url, label, created_at, removed, \
     (SELECT name FROM slack_channels WHERE kind = 'slack' AND channel = json_extract(ref, '$.channel'))";
const OP_COLS: &str = "id, item_id, actor, at, write, prior, state, error, target, tries";

fn json_col<T: DeserializeOwned>(r: &SqlRow, idx: usize) -> rusqlite::Result<T> {
    let s: String = r.get(idx)?;
    parse_col(idx, &s)
}

fn json_opt<T: DeserializeOwned>(r: &SqlRow, idx: usize) -> rusqlite::Result<Option<T>> {
    let s: Option<String> = r.get(idx)?;
    s.map(|s| parse_col(idx, &s)).transpose()
}

fn parse_col<T: DeserializeOwned>(idx: usize, s: &str) -> rusqlite::Result<T> {
    serde_json::from_str(s).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn board_from_row(r: &SqlRow) -> rusqlite::Result<Board> {
    Ok(Board {
        id: r.get(0)?,
        rev: r.get(1)?,
        slug: r.get(2)?,
        name: r.get(3)?,
        sources: json_col(r, 4)?,
        archived: r.get(5)?,
        updated_at: r.get(6)?,
    })
}

fn item_from_row(r: &SqlRow) -> rusqlite::Result<Item> {
    Ok(Item {
        id: r.get(0)?,
        rev: r.get(1)?,
        board_id: r.get(2)?,
        title: r.get(3)?,
        brief: r.get(4)?,
        waiting: json_opt(r, 5)?,
        closed: json_opt(r, 6)?,
        ticket: r.get(7)?,
        doc: r.get(8)?,
        pr: r.get(9)?,
        deleted: r.get(10)?,
        created_at: r.get(11)?,
        updated_at: r.get(12)?,
        updated_by: r.get(13)?,
        number: r.get(14)?,
        hidden: r.get(15)?,
        links: Vec::new(),
    })
}

fn link_from_row(r: &SqlRow) -> rusqlite::Result<(Link, bool)> {
    Ok((
        Link {
            id: r.get(0)?,
            item_id: r.get(1)?,
            rev: r.get(2)?,
            kind: r.get(3)?,
            reference: json_col(r, 4)?,
            url: r.get(5)?,
            label: r.get(6)?,
            created_at: r.get(7)?,
            channel_name: r.get(9)?,
        },
        r.get(8)?,
    ))
}

fn op_from_row(r: &SqlRow) -> rusqlite::Result<Op> {
    let state: String = r.get(6)?;
    Ok(Op {
        id: r.get(0)?,
        item_id: r.get(1)?,
        actor: r.get(2)?,
        at: r.get(3)?,
        write: json_col(r, 4)?,
        from: json_opt(r, 5)?,
        state: parse_col(6, &format!("\"{state}\""))?,
        error: r.get(7)?,
        target: r.get(8)?,
        tries: r.get(9)?,
    })
}

fn ops_where(c: &Connection, clause: &str, arg: i64) -> Result<Vec<Op>> {
    let mut stmt = c.prepare(&format!(
        "SELECT {OP_COLS} FROM ops WHERE {clause} ORDER BY id"
    ))?;
    let rows = stmt.query_map([arg], op_from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Writes to a ticket that haven't ended, from any item.
fn ops_on(c: &Connection, key: &str) -> Result<Vec<Op>> {
    let mut stmt = c.prepare(&format!(
        "SELECT {OP_COLS} FROM ops
         WHERE target = ?1 AND state IN ('queued', 'sending', 'failed') ORDER BY id"
    ))?;
    let rows = stmt.query_map([key], op_from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn insert_op(
    tx: &mut Tx,
    item_id: i64,
    target: Option<&str>,
    write: &Write,
    prior: Option<&Write>,
) -> Result<Op> {
    tx.tx.execute(
        "INSERT INTO ops (item_id, target, actor, at, write, prior, state)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'queued')",
        params![
            item_id,
            target,
            tx.actor,
            now(),
            json!(write).to_string(),
            prior.map(|p| json!(p).to_string())
        ],
    )?;
    op_by_id(&tx.tx, tx.tx.last_insert_rowid())
}

/// Remember the description brd wrote, as Jira gives it back. Not as it was read afterwards:
/// someone may have edited it in between, and those would be their words.
fn note_push(c: &Connection, op: &Op) -> Result<()> {
    if let Write::Description(want)
    | Write::Create(NewTicket {
        description: want, ..
    }) = &op.write
    {
        let left = adf::to_markdown(&adf::from_markdown(want));
        c.execute(
            "INSERT INTO pushes (item_id, wanted, left) VALUES (?1, ?2, ?3)
             ON CONFLICT (item_id) DO UPDATE SET wanted = excluded.wanted, left = excluded.left",
            params![op.item_id, hash(want), hash(&left)],
        )?;
    }
    Ok(())
}

fn op_by_id(c: &Connection, id: i64) -> Result<Op> {
    ops_where(c, "id = ?1", id)?
        .pop()
        .ok_or_else(|| Error::NotFound(format!("op {id} not found")))
}

fn set_op(c: &Connection, id: i64, state: OpState, error: Option<&str>) -> Result<()> {
    let state = json!(state);
    c.execute(
        "UPDATE ops SET state = ?2, error = ?3, done_at = ?4 WHERE id = ?1",
        params![id, state.as_str(), error, now()],
    )?;
    Ok(())
}

/// Two boards may each run a source by the same name.
fn signal_source(slug: &str, name: &str) -> String {
    format!("{slug}.{name}")
}

/// Cache a fetched ticket, unless it is older than what is known: Jira's search trails its own
/// writes. It also leaves out comments past the first few, which a direct read brought.
fn save_ticket(c: &Connection, t: &Ticket, news: bool) -> Result<()> {
    let mut t = t.clone();
    if let Some(Remote::Ticket(old)) = remote(c, &ticket_key(&t.key))? {
        if t.updated_at < old.updated_at {
            return Ok(());
        }
        if t.updated_at == old.updated_at && old.comments.len() > t.comments.len() {
            t.comments = old.comments;
        }
    }
    save_remote(c, &Remote::Ticket(t), news)
}

fn remote(c: &Connection, key: &str) -> Result<Option<Remote>> {
    Ok(
        c.query_row("SELECT data FROM remotes WHERE key = ?1", [key], |r| {
            json_col(r, 0)
        })
        .optional()?,
    )
}

fn remotes(c: &Connection) -> Result<HashMap<String, Remote>> {
    let mut stmt = c.prepare("SELECT key, data FROM remotes")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, json_col(r, 1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Cache a remote. A change to what it was before is logged when it is `news`: when someone or
/// something other than brd made it.
fn save_remote(c: &Connection, r: &Remote, news: bool) -> Result<()> {
    let key = r.key();
    let old = remote(c, &key)?;
    if old.as_ref() == Some(r) {
        return Ok(());
    }
    if let Some(old) = old.filter(|_| news) {
        let changes: Vec<Change> = (old.telling().into_iter().zip(r.telling()))
            .filter(|(a, b)| a.1 != b.1)
            .map(|((field, from), (_, to))| Change {
                field: field.into(),
                from: from.into(),
                to: to.into(),
            })
            .collect();
        if !changes.is_empty() {
            c.execute(
                "INSERT INTO remote_revs (key, at, changes) VALUES (?1, ?2, ?3)",
                params![key, now(), json!(changes).to_string()],
            )?;
        }
    }
    c.execute(
        "INSERT INTO remotes (key, data, at) VALUES (?1, ?2, ?3)
         ON CONFLICT (key) DO UPDATE SET data = excluded.data, at = excluded.at",
        params![key, json!(r).to_string(), now()],
    )?;
    Ok(())
}

/// How far you are with each PR you have begun, by its key.
fn progress(c: &Connection) -> Result<HashMap<String, Progress>> {
    let mut stmt = c.prepare(
        "SELECT pr, total, left_, seen NOT IN ('', head) FROM reviews
         WHERE head <> '' AND (seen <> '' OR marks <> '')",
    )?;
    let rows = stmt.query_map([], |r| {
        let p = Progress {
            total: r.get(1)?,
            left: r.get(2)?,
            moved: r.get(3)?,
        };
        Ok((r.get(0)?, p))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn me(c: &Connection) -> Result<Me> {
    let get = |source: &str| {
        c.query_row("SELECT id, name FROM me WHERE source = ?1", [source], |r| {
            Ok(Person {
                id: r.get(0)?,
                name: r.get(1)?,
            })
        })
        .optional()
    };
    Ok(Me {
        jira: get("jira")?,
        github: get("github")?.map(|p| p.id),
    })
}

fn set_me(c: &Connection, source: &str, id: &str, name: &str) -> Result<()> {
    c.execute(
        "INSERT INTO me (source, id, name) VALUES (?1, ?2, ?3)
         ON CONFLICT (source) DO UPDATE SET id = excluded.id, name = excluded.name
         WHERE id != excluded.id OR name != excluded.name",
        [source, id, name],
    )?;
    Ok(())
}

fn claims(c: &Connection) -> Result<HashMap<i64, Claim>> {
    let stale = ago(CLAIM_MINUTES * 60);
    let mut stmt = c.prepare("SELECT item_id, actor, session, place, at, beat FROM claims")?;
    let rows = stmt.query_map([], |r| {
        let beat: String = r.get(5)?;
        Ok((
            r.get(0)?,
            Claim {
                actor: r.get(1)?,
                session: r.get(2)?,
                place: r.get(3)?,
                at: r.get(4)?,
                stale: beat < stale,
                beat,
            },
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Put aside what no session has been told, but not news.
fn untell(c: &Connection, item: i64) -> Result<()> {
    c.execute(
        &format!(
            "UPDATE events SET told = '' WHERE item_id = ?1 AND told IS NULL AND actor NOT IN {NEWS}"
        ),
        [item],
    )?;
    Ok(())
}

fn add_event(c: &Connection, item: i64, actor: &str, text: &str) -> Result<()> {
    c.execute(
        "INSERT INTO events (item_id, at, actor, text) VALUES (?1, ?2, ?3, ?4)",
        params![item, now(), actor, text],
    )?;
    Ok(())
}

/// The items that a session is on, of any board: one board's sync reads PRs that another shows too.
fn claimed_rows(c: &Connection) -> Result<Vec<Row>> {
    let claims = claims(c)?;
    let mut boards = HashSet::new();
    for id in claims.keys() {
        boards.insert(item_by_id(c, *id)?.board_id);
    }
    let mut out = vec![];
    for id in boards {
        out.extend(derive(c, &board_by_id(c, id)?, None)?);
    }
    out.retain(|r| r.claim.is_some());
    Ok(out)
}

fn stale_at(beat: &str) -> Option<String> {
    let at = chrono::DateTime::parse_from_rfc3339(beat).ok()?.to_utc();
    let at = at + chrono::Duration::minutes(CLAIM_MINUTES);
    Some(at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

/// The item an id stands for, after any joining.
fn canonical(c: &Connection, id: i64) -> Result<i64> {
    let into = c
        .query_row(
            "SELECT into_id FROM aliases WHERE item_id = ?1",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(into.unwrap_or(id))
}

fn aliases(c: &Connection) -> Result<Vec<(i64, i64)>> {
    let mut stmt = c.prepare("SELECT item_id, into_id FROM aliases ORDER BY item_id")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The description last written for each item.
fn pushes(c: &Connection) -> Result<HashMap<i64, Pushed>> {
    let mut stmt = c.prepare("SELECT item_id, wanted, left FROM pushes")?;
    let rows = stmt.query_map([], |r| {
        let (wanted, left) = (r.get(1)?, r.get(2)?);
        Ok((r.get(0)?, Pushed { wanted, left }))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Runs of the reviewer, the last first. In `clause`, `?1` is when one that goes on was heard from at
/// the latest.
fn judgings(c: &Connection, clause: &str, args: &[&dyn ToSql]) -> Result<Vec<Judging>> {
    let mut stmt = c.prepare(&format!(
        "SELECT id, item_id, at, actor, model, ended, steps, doing, prs, ready, text, tokens, cost, beat > ?1
         FROM judgings WHERE {clause} ORDER BY id DESC"
    ))?;
    let alive = ago(JUDGE_DEAD);
    let args = [&[&alive as &dyn ToSql], args].concat();
    let rows = stmt.query_map(&args[..], |r| {
        let ended: Option<String> = r.get(5)?;
        let ready: Option<bool> = r.get(9)?;
        let state = match (&ended, ready, r.get(13)?) {
            (None, _, true) => Judged::Running,
            (_, Some(true), _) => Judged::Ready,
            (_, Some(false), _) => Judged::NotReady,
            _ => Judged::Failed,
        };
        let text = match (&ended, state) {
            (None, Judged::Failed) => "brd stopped before it was done".into(),
            _ => r.get(10)?,
        };
        Ok(Judging {
            id: r.get(0)?,
            item_id: r.get(1)?,
            at: r.get(2)?,
            by: r.get(3)?,
            model: r.get(4)?,
            state,
            prs: json_col(r, 8)?,
            text,
            steps: r.get(6)?,
            doing: r.get(7)?,
            ended,
            tokens: json_opt(r, 11)?,
            cost: r.get(12)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Local state of every item, by id.
fn locals(c: &Connection) -> Result<HashMap<i64, Local>> {
    let mut out: HashMap<i64, Local> = HashMap::new();
    let aliases = aliases(c)?;
    for (id, claim) in claims(c)? {
        let l = out.entry(id).or_default();
        // An agent that went quiet leaves the work with you, which is news.
        if claim.stale {
            l.news_at = stale_at(&claim.beat);
        }
        l.claim = Some(claim);
    }
    for op in ops_where(c, "state IN ('queued', 'sending', 'failed') AND ?1 > 0", 1)? {
        out.entry(op.item_id).or_default().ops.push(op);
    }
    for j in judgings(
        c,
        "id IN (SELECT MAX(id) FROM judgings
           WHERE ready IS NOT NULL OR (ended IS NULL AND beat > ?1) GROUP BY item_id)",
        &[],
    )? {
        let l = out.entry(j.item_id).or_default();
        l.judged = Some(j);
    }
    let mut stmt = c.prepare(&format!(
        "SELECT item_id, text FROM events WHERE told IS NULL AND actor NOT IN {NEWS} ORDER BY id"
    ))?;
    for r in stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
        let (id, text): (i64, String) = r?;
        out.entry(id).or_default().untold.push(text);
    }
    for (id, pushed) in pushes(c)? {
        out.entry(id).or_default().pushed = Some(pushed);
    }
    let mut stmt = c.prepare(
        "SELECT e.item_id, e.body, t.at FROM entries e JOIN txns t ON t.id = e.txn_id
         WHERE e.kind = 'seen'",
    )?;
    for r in stmt.query_map([], |r| Ok((r.get(0)?, json_col(r, 1)?, r.get(2)?)))? {
        let (id, o, at): (i64, Occurrence, String) = r?;
        let l = out.entry(id).or_default();
        l.seen.push(o);
        l.recorded_at = l.recorded_at.take().max(Some(at));
    }
    for ask in asks(c, "1 = ?1", 1)? {
        out.entry(ask.item_id).or_default().asks.push(ask);
    }
    let mut stmt = c.prepare(&format!(
        "SELECT item_id, MAX(t.at) FROM (
           SELECT item_id, txn_id FROM item_revs
           UNION ALL SELECT l.item_id, r.txn_id FROM link_revs r JOIN links l ON l.id = r.link_id
           UNION ALL SELECT item_id, txn_id FROM entries
         ) x JOIN txns t ON t.id = x.txn_id WHERE NOT {YOURS} GROUP BY item_id"
    ))?;
    for r in stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
        let (id, at): (i64, String) = r?;
        let l = out.entry(id).or_default();
        l.news_at = l.news_at.take().max(Some(at));
    }
    // Entries stay on the item they were made on, and show on the one it turned out to be.
    for (from, into) in aliases {
        if let Some(old) = out.remove(&from) {
            let l = out.entry(into).or_default();
            l.asks.extend(old.asks);
            l.seen.extend(old.seen);
            l.recorded_at = l.recorded_at.take().max(old.recorded_at);
            l.news_at = l.news_at.take().max(old.news_at);
        }
    }
    for l in out.values_mut() {
        l.seen.sort_by(|a, b| b.at.cmp(&a.at));
    }
    Ok(out)
}

fn add_entry(tx: &mut Tx, item: i64, kind: &str, ask: Option<i64>, body: &Value) -> Result<i64> {
    let txn = tx.txn()?;
    tx.tx.execute(
        "INSERT INTO entries (item_id, txn_id, kind, ask_id, body) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![item, txn, kind, ask, body.to_string()],
    )?;
    Ok(tx.tx.last_insert_rowid())
}

fn asks(c: &Connection, clause: &str, arg: i64) -> Result<Vec<Ask>> {
    let mut stmt = c.prepare(&format!(
        "SELECT e.id, e.item_id, t.at, t.actor, e.body, a.body, at.at
         FROM entries e JOIN txns t ON t.id = e.txn_id
         LEFT JOIN entries a ON a.ask_id = e.id AND a.kind = 'answer'
         LEFT JOIN txns at ON at.id = a.txn_id
         WHERE e.kind = 'ask' AND {clause} ORDER BY e.id"
    ))?;
    let rows = stmt.query_map([arg], |r| {
        let q: NewAsk = json_col(r, 4)?;
        let a: Option<Value> = json_opt(r, 5)?;
        Ok(Ask {
            id: r.get(0)?,
            item_id: r.get(1)?,
            at: r.get(2)?,
            by: r.get(3)?,
            question: q.question,
            options: q.options,
            default: q.default,
            answer: a.and_then(|a| Some(a["answer"].as_str()?.to_string())),
            answered_at: r.get(6)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn ask_by_id(c: &Connection, id: i64) -> Result<Ask> {
    asks(c, "e.id = ?1", id)?
        .pop()
        .ok_or_else(|| Error::NotFound(format!("ask {id} not found")))
}

/// An option by its number or its words; anything else is the answer itself.
fn pick(options: &[String], text: &str) -> String {
    let t = text.trim();
    t.parse::<usize>()
        .ok()
        .and_then(|n| options.get(n.checked_sub(1)?))
        .or_else(|| options.iter().find(|o| o.eq_ignore_ascii_case(t)))
        .map_or_else(|| t.to_string(), String::clone)
}

fn find_board(c: &Connection, slug: &str) -> Result<Board> {
    c.query_row(
        &format!("SELECT {BOARD_COLS} FROM board_current WHERE slug = ?1"),
        [slug],
        board_from_row,
    )
    .optional()?
    .ok_or_else(|| Error::NotFound(format!("board '{slug}' not found")))
}

fn board_by_id(c: &Connection, id: i64) -> Result<Board> {
    c.query_row(
        &format!("SELECT {BOARD_COLS} FROM board_current WHERE id = ?1"),
        [id],
        board_from_row,
    )
    .optional()?
    .ok_or_else(|| Error::NotFound(format!("board {id} not found")))
}

fn ensure_slug_free(c: &Connection, slug: &str, except: Option<i64>) -> Result<()> {
    let taken: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM board_current WHERE slug = ?1 AND id IS NOT ?2)",
        params![slug, except],
        |r| r.get(0),
    )?;
    if taken {
        return Err(Error::Conflict(format!("board slug '{slug}' is taken")));
    }
    Ok(())
}

fn insert_board_rev(c: &Connection, txn: i64, b: &Board) -> Result<()> {
    c.execute(
        "INSERT INTO board_revs (board_id, rev, txn_id, slug, name, columns, sources, archived)
         VALUES (?1, ?2, ?3, ?4, ?5, '[]', ?6, ?7)",
        params![
            b.id,
            b.rev,
            txn,
            b.slug,
            b.name,
            json!(b.sources).to_string(),
            b.archived
        ],
    )?;
    Ok(())
}

fn validate_slug(s: &str) -> Result<()> {
    let ok = !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !ok {
        return Err(Error::BadRequest(format!(
            "invalid board slug '{s}': use lowercase letters, digits, '-' or '_'"
        )));
    }
    Ok(())
}

fn check_rev(what: &str, name: &str, current: i64, base: Option<i64>) -> Result<()> {
    match base {
        Some(b) if b != current => Err(Error::Conflict(format!(
            "{what} {name} changed: it is at rev {current}, your edit was based on rev {b}"
        ))),
        _ => Ok(()),
    }
}

fn one_line(what: &str, s: &str) -> Result<String> {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.is_empty() {
        return Err(Error::BadRequest(format!("{what} cannot be empty")));
    }
    Ok(s)
}

fn short(what: &str, s: &str) -> Result<String> {
    let s = s.trim();
    let n = s.chars().count();
    if n > ENTRY_MAX {
        return Err(Error::BadRequest(format!(
            "{what} is {n} characters; at most {ENTRY_MAX}"
        )));
    }
    Ok(s.to_string())
}

/// A brief stays brief. One from before the limit may be edited as long as it gets no longer.
fn check_brief(new: &str, old: &str) -> Result<String> {
    let new = new.trim();
    let n = new.chars().count();
    if n > BRIEF_MAX.max(old.chars().count()) {
        return Err(Error::BadRequest(format!(
            "the brief is {n} characters; at most {BRIEF_MAX}. Say what happens; evidence goes on \
             the ticket, and each recurrence is a `brd seen`"
        )));
    }
    Ok(new.to_string())
}

fn check_waiting(w: Waiting) -> Result<Waiting> {
    let on = (w.on.map(|o| short("who it waits on", &o)).transpose()?).filter(|o| !o.is_empty());
    let until = w.until.filter(|u| !u.trim().is_empty());
    if let Some(u) = &until
        && chrono::NaiveDate::parse_from_str(u, "%Y-%m-%d").is_err()
    {
        return Err(Error::BadRequest(format!("'{u}' is not a YYYY-MM-DD date")));
    }
    if on.is_none() && until.is_none() {
        return Err(Error::BadRequest(
            "waiting needs someone, a date, or both".into(),
        ));
    }
    Ok(Waiting { on, until })
}

/// The close says where the work went.
fn check_closed(c: Closed, item: &Item) -> Result<Closed> {
    let to = c.to.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    match c.outcome {
        Outcome::Recorded if !item.links.iter().any(|l| l.kind == "jira") => {
            Err(Error::BadRequest(
                "recorded where? Link the Jira issue, or name it in the close".into(),
            ))
        }
        Outcome::HandedOff if to.is_none() => Err(Error::BadRequest("handed off to whom?".into())),
        outcome => Ok(Closed {
            outcome,
            to,
            // Given when a close is put back; naming another outcome doesn't close it again.
            at: (c.at)
                .or_else(|| item.closed.as_ref()?.at.clone())
                .or_else(|| Some(now())),
        }),
    }
}

/// Not deleted, with links.
fn board_items(c: &Connection, board_id: i64) -> Result<Vec<Item>> {
    let mut stmt = c.prepare(&format!(
        "SELECT {ITEM_COLS} FROM item_current WHERE board_id = ?1 AND deleted = 0 ORDER BY id"
    ))?;
    let mut items: Vec<Item> = stmt
        .query_map([board_id], item_from_row)?
        .collect::<rusqlite::Result<_>>()?;
    let mut stmt = c.prepare(&format!(
        "SELECT {LINK_COLS} FROM link_current
         WHERE removed = 0 AND item_id IN (SELECT id FROM items WHERE board_id = ?1)
         ORDER BY id"
    ))?;
    let mut by_item: HashMap<i64, Vec<Link>> = HashMap::new();
    for row in stmt.query_map([board_id], link_from_row)? {
        let (link, _) = row?;
        by_item.entry(link.item_id).or_default().push(link);
    }
    for item in &mut items {
        item.links = by_item.remove(&item.id).unwrap_or_default();
    }
    Ok(items)
}

/// What people call an item.
fn called(i: &Item) -> String {
    (i.ticket.clone())
        .or_else(|| i.doc.clone())
        .or_else(|| i.number.map(|n| format!("#{n}")))
        .unwrap_or_else(|| i.title.clone())
}

fn item_by_id(c: &Connection, id: i64) -> Result<Item> {
    let mut item = c
        .query_row(
            &format!("SELECT {ITEM_COLS} FROM item_current WHERE id = ?1"),
            [id],
            item_from_row,
        )
        .optional()?
        .ok_or_else(|| Error::NotFound(format!("item #{id} not found")))?;
    let mut stmt = c.prepare(&format!(
        "SELECT {LINK_COLS} FROM link_current WHERE item_id = ?1 AND removed = 0 ORDER BY id"
    ))?;
    item.links = stmt
        .query_map([id], link_from_row)?
        .map(|r| r.map(|(l, _)| l))
        .collect::<rusqlite::Result<_>>()?;
    Ok(item)
}

#[derive(Debug, Clone, Default, PartialEq)]
struct ItemState {
    title: String,
    brief: String,
    waiting: Option<Waiting>,
    closed: Option<Closed>,
    ticket: Option<String>,
    doc: Option<String>,
    pr: Option<String>,
    hidden: bool,
    deleted: bool,
}

impl ItemState {
    fn of(i: &Item) -> Self {
        Self {
            title: i.title.clone(),
            brief: i.brief.clone(),
            waiting: i.waiting.clone(),
            closed: i.closed.clone(),
            ticket: i.ticket.clone(),
            doc: i.doc.clone(),
            pr: i.pr.clone(),
            hidden: i.hidden,
            deleted: i.deleted,
        }
    }
}

fn insert_item(tx: &mut Tx, board_id: i64, s: &ItemState) -> Result<i64> {
    let txn = tx.txn()?;
    let own = s.ticket.is_none() && s.doc.is_none() && s.pr.is_none();
    tx.tx.execute(
        "INSERT INTO items (board_id, number)
         VALUES (?1, CASE WHEN ?2 THEN (SELECT COALESCE(MAX(number), 0) + 1 FROM items) END)",
        params![board_id, own],
    )?;
    let id = tx.tx.last_insert_rowid();
    insert_item_rev(&tx.tx, id, 1, txn, s)?;
    Ok(id)
}

fn revise_item(tx: &mut Tx, cur: &Item, next: &ItemState) -> Result<Item> {
    if *next == ItemState::of(cur) {
        return Ok(cur.clone());
    }
    let txn = tx.txn()?;
    insert_item_rev(&tx.tx, cur.id, cur.rev + 1, txn, next)?;
    item_by_id(&tx.tx, cur.id)
}

fn insert_item_rev(c: &Connection, id: i64, rev: i64, txn: i64, s: &ItemState) -> Result<()> {
    c.execute(
        "INSERT INTO item_revs (item_id, rev, txn_id, title, description, status, note, rank,
                                deleted, waiting, closed, ticket, doc, pr, hidden)
         VALUES (?1, ?2, ?3, ?4, ?5, '', '', 0, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            id,
            rev,
            txn,
            s.title,
            s.brief,
            s.deleted,
            s.waiting.as_ref().map(|w| json!(w).to_string()),
            s.closed.as_ref().map(|c| json!(c).to_string()),
            s.ticket,
            s.doc,
            s.pr,
            s.hidden
        ],
    )?;
    Ok(())
}

fn add_link(tx: &mut Tx, item_id: i64, url: &str, label: Option<String>) -> Result<Link> {
    let parsed = links::parse(url).map_err(Error::BadRequest)?;
    // Identity: kind + ref for structured kinds, the URL for generic links.
    let identity = if parsed.kind == "url" {
        parsed.url.clone()
    } else {
        parsed.reference.to_string()
    };
    let dup: bool = tx.tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM link_current
                       WHERE item_id = ?1 AND removed = 0 AND kind = ?2
                         AND (CASE WHEN kind = 'url' THEN url ELSE ref END) = ?3)",
        params![item_id, parsed.kind, identity],
        |r| r.get(0),
    )?;
    if dup {
        return Err(Error::Conflict(format!("it already links {}", parsed.url)));
    }
    let txn = tx.txn()?;
    tx.tx
        .execute("INSERT INTO links (item_id) VALUES (?1)", [item_id])?;
    let id = tx.tx.last_insert_rowid();
    tx.tx.execute(
        "INSERT INTO link_revs (link_id, rev, txn_id, kind, ref, url, label, removed)
         VALUES (?1, 1, ?2, ?3, ?4, ?5, ?6, 0)",
        params![
            id,
            txn,
            parsed.kind,
            parsed.reference.to_string(),
            parsed.url,
            label
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
        ],
    )?;
    Ok(link_by_id(&tx.tx, id)?.0)
}

fn link_by_id(c: &Connection, id: i64) -> Result<(Link, bool)> {
    c.query_row(
        &format!("SELECT {LINK_COLS} FROM link_current WHERE id = ?1"),
        [id],
        link_from_row,
    )
    .optional()?
    .ok_or_else(|| Error::NotFound(format!("link {id} not found")))
}

/// Field-level changes per revision, links and entries of one item. `status` and `note` are from
/// before v4.
fn item_history(c: &Connection, id: i64) -> Result<Vec<Activity>> {
    const FIELDS: &[&str] = &[
        "title", "brief", "status", "note", "waiting", "closed", "ticket", "doc", "hidden",
        "deleted",
    ];
    let mut out = vec![];
    let mut stmt = c.prepare(
        "SELECT t.at, t.actor, r.title, r.description, r.status, r.note, r.waiting, r.closed,
                r.ticket, r.doc, r.deleted, r.hidden
         FROM item_revs r JOIN txns t ON t.id = r.txn_id WHERE r.item_id = ?1 ORDER BY r.rev",
    )?;
    let mut prev: Option<Value> = None;
    for row in stmt.query_map([id], |r| {
        let snap = json!({
            "title": r.get::<_, String>(2)?,
            "brief": r.get::<_, String>(3)?,
            "status": r.get::<_, String>(4)?,
            "note": r.get::<_, String>(5)?,
            "waiting": json_opt::<Value>(r, 6)?,
            "closed": json_opt::<Value>(r, 7)?,
            "ticket": r.get::<_, Option<String>>(8)?,
            "doc": r.get::<_, Option<String>>(9)?,
            "deleted": r.get::<_, bool>(10)?,
            "hidden": r.get::<_, bool>(11)?,
        });
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, snap))
    })? {
        let (at, by, snap) = row?;
        let empty = |v: &Value| v.is_null() || *v == json!("") || *v == json!(false);
        let changes: Vec<Change> = FIELDS
            .iter()
            .filter_map(|&f| {
                let to = snap[f].clone();
                let from = prev.as_ref().map_or(Value::Null, |p| p[f].clone());
                let retired = matches!(f, "status" | "note") && empty(&to);
                (from != to && !retired && !(empty(&from) && empty(&to))).then(|| Change {
                    field: f.into(),
                    from,
                    to,
                })
            })
            .collect();
        prev = Some(snap);
        if !changes.is_empty() {
            out.push(Activity {
                at,
                by,
                on: "item".into(),
                changes,
            });
        }
    }
    let mut stmt = c.prepare(
        "SELECT t.at, t.actor, r.url, r.removed FROM link_revs r
         JOIN links l ON l.id = r.link_id JOIN txns t ON t.id = r.txn_id
         WHERE l.item_id = ?1 AND (r.rev = 1 OR r.removed)",
    )?;
    for row in stmt.query_map([id], |r| {
        let (url, removed): (String, bool) = (r.get(2)?, r.get(3)?);
        let (from, to) = if removed {
            (json!(url), Value::Null)
        } else {
            (Value::Null, json!(url))
        };
        Ok(Activity {
            at: r.get(0)?,
            by: r.get(1)?,
            on: "link".into(),
            changes: vec![Change {
                field: "link".into(),
                from,
                to,
            }],
        })
    })? {
        out.push(row?);
    }
    let mut stmt = c.prepare(
        "SELECT t.at, t.actor, e.kind, e.body FROM entries e JOIN txns t ON t.id = e.txn_id
         WHERE e.item_id = ?1",
    )?;
    for row in stmt.query_map([id], |r| {
        let kind: String = r.get(2)?;
        let body: Value = json_col(r, 3)?;
        let to = match kind.as_str() {
            "ask" => body["question"].clone(),
            "answer" => body["answer"].clone(),
            _ => body,
        };
        Ok(Activity {
            at: r.get(0)?,
            by: r.get(1)?,
            on: "item".into(),
            changes: vec![Change {
                field: kind,
                from: Value::Null,
                to,
            }],
        })
    })? {
        out.push(row?);
    }
    // What GitHub said is there as the changes to its PRs.
    let mut stmt = c.prepare(
        "SELECT at, actor, text FROM events WHERE item_id = ?1 AND actor <> 'github' AND text LIKE 'said: %'",
    )?;
    for row in stmt.query_map([id], |r| {
        let text: String = r.get(2)?;
        Ok(Activity {
            at: r.get(0)?,
            by: r.get(1)?,
            on: "item".into(),
            changes: vec![Change {
                field: "said".into(),
                from: Value::Null,
                to: json!(text.trim_start_matches("said: ")),
            }],
        })
    })? {
        out.push(row?);
    }
    Ok(out)
}

#[cfg(test)]
#[path = "store_tests.rs"]
pub mod tests;
