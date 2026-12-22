//! SQLite persistence. Append-only: every mutation inserts one `txns` row plus revision rows.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde_json::{Value, json};

use crate::links;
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

const SCHEMA_VERSION: i64 = 3;
const RANK_EPSILON: f64 = 1e-9;

pub struct Store {
    conn: Connection,
    actor: String,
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

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

impl Store {
    pub fn open(path: &Path, actor: impl Into<String>) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| Error::BadRequest(format!("cannot create {}: {e}", dir.display())))?;
        }
        Self::init(Connection::open(path)?, actor.into())
    }

    #[cfg(test)]
    pub fn open_in_memory(actor: &str) -> Result<Self> {
        Self::init(Connection::open_in_memory()?, actor.into())
    }

    fn init(conn: Connection, actor: String) -> Result<Self> {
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
        // Hold the write lock while checking and migrating, so a CLI command and the
        // server opening a fresh DB at the same time don't both run the migration.
        let mut conn = conn;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(Error::BadRequest(format!(
                "database schema v{version} is newer than this brd (v{SCHEMA_VERSION})"
            )));
        }
        Tx {
            tx,
            actor: "migration",
            txn_id: None,
        }
        .migrate(version)?;
        Ok(Self { conn, actor })
    }

    fn write<T>(&mut self, f: impl FnOnce(&mut Tx) -> Result<T>) -> Result<T> {
        let mut tx = Tx {
            tx: self
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)?,
            actor: &self.actor,
            txn_id: None,
        };
        let out = f(&mut tx)?;
        tx.tx.commit()?;
        Ok(out)
    }

    pub fn max_txn(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("SELECT COALESCE(MAX(id), 0) FROM txns", [], |r| r.get(0))?)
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

    pub fn board_with_items(&self, slug: &str, include_deleted: bool) -> Result<BoardWithItems> {
        let board = find_board(&self.conn, slug)?;
        let items = board_items(&self.conn, board.id, include_deleted)?;
        Ok(BoardWithItems { board, items })
    }

    pub fn create_board(&mut self, new: NewBoard) -> Result<Board> {
        let slug = new.slug.trim().to_string();
        validate_slug(&slug)?;
        let name = new
            .name
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty());
        let name = name.unwrap_or_else(|| slug.clone());
        let columns = new.columns.unwrap_or_else(default_columns);
        validate_columns(&columns)?;
        self.write(|tx| {
            ensure_slug_free(&tx.tx, &slug, None)?;
            let txn = tx.txn()?;
            tx.tx.execute("INSERT INTO boards DEFAULT VALUES", [])?;
            let id = tx.tx.last_insert_rowid();
            insert_board_rev(&tx.tx, id, 1, txn, &slug, &name, &columns, false)?;
            board_by_id(&tx.tx, id)
        })
    }

    pub fn patch_board(&mut self, slug: &str, patch: BoardPatch) -> Result<Board> {
        self.write(|tx| {
            let cur = find_board(&tx.tx, slug)?;
            check_rev("board", &cur.slug, cur.rev, patch.base_rev)?;
            let new_slug = patch.slug.map(|s| s.trim().to_string()).unwrap_or(cur.slug.clone());
            let name = patch.name.map(|n| n.trim().to_string()).unwrap_or(cur.name.clone());
            let columns = patch.columns.unwrap_or(cur.columns.clone());
            let archived = patch.archived.unwrap_or(cur.archived);
            if name.is_empty() {
                return Err(Error::BadRequest("board name cannot be empty".into()));
            }
            validate_slug(&new_slug)?;
            validate_columns(&columns)?;
            if new_slug != cur.slug {
                ensure_slug_free(&tx.tx, &new_slug, Some(cur.id))?;
            }
            let keys: HashSet<&str> = columns.iter().map(|c| c.key.as_str()).collect();
            let removed: Vec<&str> = cur
                .columns
                .iter()
                .map(|c| c.key.as_str())
                .filter(|k| !keys.contains(k))
                .collect();
            for key in removed {
                let n: i64 = tx.tx.query_row(
                    "SELECT COUNT(*) FROM item_current WHERE board_id = ?1 AND status = ?2 AND deleted = 0",
                    params![cur.id, key],
                    |r| r.get(0),
                )?;
                if n > 0 {
                    return Err(Error::Conflict(format!(
                        "column '{key}' still has {n} item(s); move or archive them first"
                    )));
                }
            }
            if new_slug == cur.slug
                && name == cur.name
                && columns == cur.columns
                && archived == cur.archived
            {
                return Ok(cur);
            }
            let txn = tx.txn()?;
            insert_board_rev(
                &tx.tx,
                cur.id,
                cur.rev + 1,
                txn,
                &new_slug,
                &name,
                &columns,
                archived,
            )?;
            board_by_id(&tx.tx, cur.id)
        })
    }

    pub fn board_history(&self, slug: &str) -> Result<Vec<HistoryEntry>> {
        let board = find_board(&self.conn, slug)?;
        let mut stmt = self.conn.prepare(
            "SELECT r.rev, r.txn_id, t.at, t.actor, r.slug, r.name, r.columns, r.archived
             FROM board_revs r JOIN txns t ON t.id = r.txn_id
             WHERE r.board_id = ?1 ORDER BY r.rev",
        )?;
        let rows = stmt.query_map([board.id], |r| {
            let columns: String = r.get(6)?;
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                json!({
                    "slug": r.get::<_, String>(4)?,
                    "name": r.get::<_, String>(5)?,
                    "columns": serde_json::from_str::<Value>(&columns).unwrap_or(Value::Null),
                    "archived": r.get::<_, bool>(7)?,
                }),
            ))
        })?;
        let mut out = Vec::new();
        let mut prev: Option<Value> = None;
        for row in rows {
            let (rev, txn_id, at, actor, snap) = row?;
            let changes = diff(
                prev.as_ref(),
                &snap,
                &["slug", "name", "columns", "archived"],
            );
            prev = Some(snap);
            if !changes.is_empty() {
                out.push(HistoryEntry::Board {
                    txn_id,
                    at,
                    actor,
                    rev,
                    changes,
                });
            }
        }
        Ok(out)
    }

    pub fn board_activity(&self, slug: &str, limit: usize) -> Result<Vec<ActivityEntry>> {
        let board = find_board(&self.conn, slug)?;
        let mut stmt = self
            .conn
            .prepare("SELECT id, title FROM item_current WHERE board_id = ?1")?;
        let items: Vec<(i64, String)> = stmt
            .query_map([board.id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut out = Vec::new();
        for (item_id, item_title) in items {
            for entry in item_history(&self.conn, item_id)? {
                out.push(ActivityEntry {
                    entry,
                    item_id,
                    item_title: item_title.clone(),
                });
            }
        }
        out.sort_by_key(|e| std::cmp::Reverse(e.entry.txn_id()));
        out.truncate(limit);
        Ok(out)
    }

    // ---- items ----

    pub fn item(&self, id: i64) -> Result<Item> {
        item_by_id(&self.conn, id)
    }

    pub fn create_item(&mut self, board_slug: &str, new: NewItem) -> Result<Item> {
        self.write(|tx| {
            let board = find_board(&tx.tx, board_slug)?;
            if board.archived {
                return Err(Error::BadRequest(format!("board '{}' is archived", board.slug)));
            }
            let title = new.title.trim().to_string();
            if title.is_empty() {
                return Err(Error::BadRequest("title cannot be empty".into()));
            }
            let status = match new.status {
                Some(s) => resolve_status(&board, &s)?,
                None => (board.columns.iter().find(|c| !c.hidden))
                    .unwrap_or(&board.columns[0])
                    .key
                    .clone(),
            };
            let rank: f64 = tx.tx.query_row(
                "SELECT COALESCE(MAX(rank), 0) + 1 FROM item_current WHERE board_id = ?1 AND status = ?2",
                params![board.id, status],
                |r| r.get(0),
            )?;
            let txn = tx.txn()?;
            tx.tx
                .execute("INSERT INTO items (board_id) VALUES (?1)", [board.id])?;
            let id = tx.tx.last_insert_rowid();
            let state = ItemState {
                title,
                description: new.description.unwrap_or_default(),
                status,
                note: new.note.unwrap_or_default(),
                rank,
                deleted: false,
            };
            insert_item_rev(&tx.tx, id, 1, txn, &state)?;
            for url in &new.links {
                add_link(tx, id, url, None)?;
            }
            item_by_id(&tx.tx, id)
        })
    }

    pub fn patch_item(&mut self, id: i64, patch: ItemPatch) -> Result<Item> {
        self.write(|tx| {
            let cur = item_by_id(&tx.tx, id)?;
            check_rev("item", &format!("#{id}"), cur.rev, patch.base_rev)?;
            let board = board_by_id(&tx.tx, cur.board_id)?;
            let mut next = ItemState::of(&cur);
            if let Some(t) = patch.title {
                next.title = t.trim().to_string();
                if next.title.is_empty() {
                    return Err(Error::BadRequest("title cannot be empty".into()));
                }
            }
            if let Some(d) = patch.description {
                next.description = d;
            }
            if let Some(n) = patch.note {
                next.note = n;
            }
            if let Some(d) = patch.deleted {
                next.deleted = d;
            }
            if let Some(mv) = patch.mv {
                next.status = resolve_status(&board, &mv.status)?;
                next.rank = place(tx, &cur, &next.status, mv.before_id)?;
            }
            if !next.deleted && !board.columns.iter().any(|c| c.key == next.status) {
                return Err(Error::Conflict(format!(
                    "column '{}' no longer exists on board '{}'; move the item to another column",
                    next.status, board.slug
                )));
            }
            if next == ItemState::of(&cur) {
                return Ok(cur);
            }
            let txn = tx.txn()?;
            insert_item_rev(&tx.tx, id, cur.rev + 1, txn, &next)?;
            item_by_id(&tx.tx, id)
        })
    }

    pub fn item_history(&self, id: i64) -> Result<Vec<HistoryEntry>> {
        item_by_id(&self.conn, id)?;
        item_history(&self.conn, id)
    }

    // ---- links ----

    pub fn add_link(&mut self, item_id: i64, url: &str, label: Option<String>) -> Result<Link> {
        self.write(|tx| {
            item_by_id(&tx.tx, item_id)?;
            add_link(tx, item_id, url, label)
        })
    }

    pub fn patch_link(&mut self, id: i64, patch: LinkPatch) -> Result<Link> {
        self.write(|tx| {
            let (cur, removed) = link_by_id(&tx.tx, id)?;
            if removed {
                return Err(Error::Conflict(format!("link {id} was removed")));
            }
            check_rev("link", &id.to_string(), cur.rev, patch.base_rev)?;
            let label = clean_label(patch.label);
            if label == cur.label {
                return Ok(cur);
            }
            let txn = tx.txn()?;
            tx.tx.execute(
                "INSERT INTO link_revs (link_id, rev, txn_id, kind, ref, url, label, removed)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)",
                params![
                    id,
                    cur.rev + 1,
                    txn,
                    cur.kind,
                    cur.reference.to_string(),
                    cur.url,
                    label
                ],
            )?;
            Ok(link_by_id(&tx.tx, id)?.0)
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
}

impl Store {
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
        if name.is_empty() {
            self.conn
                .execute("DELETE FROM slack_channels WHERE channel = ?1", [channel])?;
        } else {
            self.conn.execute(
                "INSERT INTO slack_channels (channel, name) VALUES (?1, ?2)
                 ON CONFLICT (channel) DO UPDATE SET name = excluded.name",
                [channel, name],
            )?;
        }
        Ok(())
    }
}

impl Tx<'_> {
    fn migrate(mut self, version: i64) -> Result<()> {
        if version < 1 {
            self.tx.execute_batch(&format!(
                "{} PRAGMA user_version = 1;",
                include_str!("schema.sql")
            ))?;
        }
        if version < 2 {
            self.tx.execute_batch(&format!(
                "{} PRAGMA user_version = 2;",
                include_str!("schema_v2.sql")
            ))?;
        }
        if version < 3 {
            self.tx.execute_batch(&format!(
                "{} PRAGMA user_version = 3;",
                include_str!("schema_v3.sql")
            ))?;
        }
        // Data migrations read through the current queries, so they run on the final schema.
        if version < 2 {
            migrate_archived_to_hidden_column(&mut self)?;
        }
        self.tx.commit()?;
        Ok(())
    }
}

pub fn parse_link(url: &str) -> Result<ParsedLink> {
    let p = links::parse(url).map_err(Error::BadRequest)?;
    Ok(ParsedLink {
        kind: p.kind.to_string(),
        reference: p.reference,
        url: p.url,
    })
}

// ---- helpers ----

const BOARD_COLS: &str = "id, rev, slug, name, columns, archived, created_at, updated_at";
const ITEM_COLS: &str = "id, rev, board_id, title, description, status, note, rank, deleted, created_at, updated_at, updated_by";
const LINK_COLS: &str = "id, item_id, rev, kind, ref, url, label, created_at, removed, \
     (SELECT name FROM slack_channels WHERE kind = 'slack' AND channel = json_extract(ref, '$.channel'))";

fn json_col(r: &Row, idx: usize) -> rusqlite::Result<Value> {
    let s: String = r.get(idx)?;
    serde_json::from_str(&s).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn board_from_row(r: &Row) -> rusqlite::Result<Board> {
    Ok(Board {
        id: r.get(0)?,
        rev: r.get(1)?,
        slug: r.get(2)?,
        name: r.get(3)?,
        columns: serde_json::from_value(json_col(r, 4)?).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(e))
        })?,
        archived: r.get(5)?,
        created_at: r.get(6)?,
        updated_at: r.get(7)?,
    })
}

fn item_from_row(r: &Row) -> rusqlite::Result<Item> {
    Ok(Item {
        id: r.get(0)?,
        rev: r.get(1)?,
        board_id: r.get(2)?,
        title: r.get(3)?,
        description: r.get(4)?,
        status: r.get(5)?,
        note: r.get(6)?,
        rank: r.get(7)?,
        deleted: r.get(8)?,
        created_at: r.get(9)?,
        updated_at: r.get(10)?,
        updated_by: r.get(11)?,
        links: Vec::new(),
    })
}

fn link_from_row(r: &Row) -> rusqlite::Result<(Link, bool)> {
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

#[allow(clippy::too_many_arguments)]
fn insert_board_rev(
    c: &Connection,
    id: i64,
    rev: i64,
    txn: i64,
    slug: &str,
    name: &str,
    columns: &[Column],
    archived: bool,
) -> Result<()> {
    c.execute(
        "INSERT INTO board_revs (board_id, rev, txn_id, slug, name, columns, archived)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            id,
            rev,
            txn,
            slug,
            name,
            serde_json::to_string(columns).expect("columns serialize"),
            archived
        ],
    )?;
    Ok(())
}

fn validate_key(what: &str, s: &str) -> Result<()> {
    let ok = !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !ok {
        return Err(Error::BadRequest(format!(
            "invalid {what} '{s}': use lowercase letters, digits, '-' or '_'"
        )));
    }
    Ok(())
}

fn validate_slug(slug: &str) -> Result<()> {
    validate_key("board slug", slug)
}

fn validate_columns(columns: &[Column]) -> Result<()> {
    if columns.is_empty() {
        return Err(Error::BadRequest(
            "a board needs at least one column".into(),
        ));
    }
    let mut seen = HashSet::new();
    for c in columns {
        validate_key("column key", &c.key)?;
        if c.name.trim().is_empty() {
            return Err(Error::BadRequest(format!(
                "column '{}' needs a name",
                c.key
            )));
        }
        if !seen.insert(&c.key) {
            return Err(Error::BadRequest(format!(
                "duplicate column key '{}'",
                c.key
            )));
        }
    }
    Ok(())
}

/// Accept a column key, or a column name case-insensitively.
fn resolve_status(board: &Board, s: &str) -> Result<String> {
    let s = s.trim();
    board
        .columns
        .iter()
        .find(|c| c.key == s)
        .or_else(|| {
            board
                .columns
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(s))
        })
        .map(|c| c.key.clone())
        .ok_or_else(|| {
            let keys: Vec<&str> = board.columns.iter().map(|c| c.key.as_str()).collect();
            Error::BadRequest(format!(
                "unknown status '{s}' on board '{}' (columns: {})",
                board.slug,
                keys.join(", ")
            ))
        })
}

/// v2 data step: v1 used `archived` both for lifecycle and junk. Each currently archived item
/// moves to a hidden "archived" column on its board (added if missing), in rank order.
fn migrate_archived_to_hidden_column(tx: &mut Tx) -> Result<()> {
    let archived: Vec<(i64, i64)> = tx
        .tx
        .prepare(
            "SELECT board_id, id FROM item_current WHERE archived = 1 ORDER BY board_id, rank, id",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut board_ids: Vec<i64> = archived.iter().map(|&(b, _)| b).collect();
    board_ids.dedup();
    for board_id in board_ids {
        let board = board_by_id(&tx.tx, board_id)?;
        let mut columns = board.columns.clone();
        match columns.iter_mut().find(|c| c.key == "archived") {
            Some(c) => c.hidden = true,
            None => columns.push(Column {
                key: "archived".into(),
                name: "Archived".into(),
                color: None,
                wip_limit: None,
                hidden: true,
            }),
        }
        let txn = tx.txn()?;
        if columns != board.columns {
            insert_board_rev(
                &tx.tx,
                board.id,
                board.rev + 1,
                txn,
                &board.slug,
                &board.name,
                &columns,
                board.archived,
            )?;
        }
        let mut rank: f64 = tx.tx.query_row(
            "SELECT COALESCE(MAX(rank), 0) FROM item_current
             WHERE board_id = ?1 AND status = 'archived' AND archived = 0",
            [board_id],
            |r| r.get(0),
        )?;
        for &(_, id) in archived.iter().filter(|&&(b, _)| b == board_id) {
            let cur = item_by_id(&tx.tx, id)?;
            rank += 1.0;
            let state = ItemState {
                status: "archived".into(),
                rank,
                deleted: false,
                ..ItemState::of(&cur)
            };
            insert_item_rev(&tx.tx, id, cur.rev + 1, txn, &state)?;
        }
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

fn board_items(c: &Connection, board_id: i64, include_deleted: bool) -> Result<Vec<Item>> {
    let mut stmt = c.prepare(&format!(
        "SELECT {ITEM_COLS} FROM item_current WHERE board_id = ?1 AND (?2 OR deleted = 0)
         ORDER BY rank, id"
    ))?;
    let mut items: Vec<Item> = stmt
        .query_map(params![board_id, include_deleted], item_from_row)?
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

#[derive(Debug, Clone, PartialEq)]
struct ItemState {
    title: String,
    description: String,
    status: String,
    note: String,
    rank: f64,
    deleted: bool,
}

impl ItemState {
    fn of(i: &Item) -> Self {
        Self {
            title: i.title.clone(),
            description: i.description.clone(),
            status: i.status.clone(),
            note: i.note.clone(),
            rank: i.rank,
            deleted: i.deleted,
        }
    }
}

/// The legacy `archived` column is left at its default (0); see the v2 migration.
fn insert_item_rev(c: &Connection, id: i64, rev: i64, txn: i64, s: &ItemState) -> Result<()> {
    c.execute(
        "INSERT INTO item_revs (item_id, rev, txn_id, title, description, status, note, rank, deleted)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![id, rev, txn, s.title, s.description, s.status, s.note, s.rank, s.deleted],
    )?;
    Ok(())
}

/// Compute the rank for `item` placed in column `status` before `before_id` (or at the end).
/// Rebalances the column with rank-only revisions when the gap is exhausted.
fn place(tx: &mut Tx, item: &Item, status: &str, before_id: Option<i64>) -> Result<f64> {
    let mut stmt = tx.tx.prepare(
        "SELECT id, rank FROM item_current
         WHERE board_id = ?1 AND status = ?2 AND deleted = 0 AND id != ?3 ORDER BY rank, id",
    )?;
    let others: Vec<(i64, f64)> = stmt
        .query_map(params![item.board_id, status, item.id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    drop(stmt);
    let same_column = item.status == status && !item.deleted;

    let Some(before_id) = before_id else {
        return Ok(match others.last() {
            Some(&(_, last)) if !(same_column && item.rank > last) => last + 1.0,
            Some(_) => item.rank,
            None if same_column => item.rank,
            None => 1.0,
        });
    };
    if before_id == item.id {
        return Err(Error::BadRequest(
            "cannot place an item before itself".into(),
        ));
    }
    let idx = others
        .iter()
        .position(|&(id, _)| id == before_id)
        .ok_or_else(|| {
            Error::BadRequest(format!("item #{before_id} is not in column '{status}'"))
        })?;
    let next = others[idx].1;
    let Some(&(_, prev)) = idx.checked_sub(1).and_then(|i| others.get(i)) else {
        return Ok(if same_column && item.rank < next {
            item.rank
        } else {
            next - 1.0
        });
    };
    if same_column && prev < item.rank && item.rank < next {
        return Ok(item.rank);
    }
    if next - prev >= RANK_EPSILON {
        return Ok((prev + next) / 2.0);
    }
    // Gap exhausted: renumber the column 1..n with the moved item at `idx`.
    let txn = tx.txn()?;
    for (pos, &(id, rank)) in others.iter().enumerate() {
        let new_rank = (if pos < idx { pos + 1 } else { pos + 2 }) as f64;
        if new_rank != rank {
            let other = item_by_id(&tx.tx, id)?;
            let state = ItemState {
                rank: new_rank,
                ..ItemState::of(&other)
            };
            insert_item_rev(&tx.tx, id, other.rev + 1, txn, &state)?;
        }
    }
    Ok((idx + 1) as f64)
}

fn clean_label(label: Option<String>) -> Option<String> {
    label
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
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
        return Err(Error::Conflict(format!(
            "item #{item_id} already links {}",
            parsed.url
        )));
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
            clean_label(label)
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

/// `archived` is the legacy v1 flag: it only shows up where it changed (v1 archiving and
/// the v2 migration), since it is false in every revision written since.
const ITEM_FIELDS: &[&str] = &[
    "title",
    "description",
    "status",
    "note",
    "deleted",
    "archived",
];

/// Field-level changes between two snapshots. Without `prev`, lists non-empty initial values.
fn diff(prev: Option<&Value>, next: &Value, fields: &[&str]) -> Vec<Change> {
    fields
        .iter()
        .filter_map(|&f| {
            let to = next[f].clone();
            let from = match prev {
                Some(p) => p[f].clone(),
                None if to == json!("") || to == json!(false) => return None,
                None => Value::Null,
            };
            (from != to).then(|| Change {
                field: f.to_string(),
                from,
                to,
            })
        })
        .collect()
}

fn item_history(c: &Connection, id: i64) -> Result<Vec<HistoryEntry>> {
    let mut out = Vec::new();
    let mut stmt = c.prepare(
        "SELECT r.rev, r.txn_id, t.at, t.actor, r.title, r.description, r.status, r.note, r.archived, r.deleted
         FROM item_revs r JOIN txns t ON t.id = r.txn_id WHERE r.item_id = ?1 ORDER BY r.rev",
    )?;
    let rows = stmt.query_map([id], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            json!({
                "title": r.get::<_, String>(4)?,
                "description": r.get::<_, String>(5)?,
                "status": r.get::<_, String>(6)?,
                "note": r.get::<_, String>(7)?,
                "archived": r.get::<_, bool>(8)?,
                "deleted": r.get::<_, bool>(9)?,
            }),
        ))
    })?;
    let mut prev: Option<Value> = None;
    for row in rows {
        let (rev, txn_id, at, actor, snap) = row?;
        let changes = diff(prev.as_ref(), &snap, ITEM_FIELDS);
        prev = Some(snap);
        if !changes.is_empty() {
            out.push(HistoryEntry::Item {
                txn_id,
                at,
                actor,
                rev,
                changes,
            });
        }
    }

    let mut stmt = c.prepare(
        "SELECT l.id, l.item_id, r.rev, r.kind, r.ref, r.url, r.label, t.at, r.removed,
                (SELECT name FROM slack_channels
                  WHERE r.kind = 'slack' AND channel = json_extract(r.ref, '$.channel')),
                r.txn_id, t.actor
         FROM link_revs r JOIN links l ON l.id = r.link_id JOIN txns t ON t.id = r.txn_id
         WHERE l.item_id = ?1 ORDER BY r.txn_id, l.id, r.rev",
    )?;
    let rows = stmt.query_map([id], |r| {
        Ok((
            link_from_row(r)?,
            r.get::<_, i64>(10)?,
            r.get::<_, String>(11)?,
        ))
    })?;
    let mut created: HashMap<i64, String> = HashMap::new();
    for row in rows {
        let ((mut link, removed), txn_id, actor) = row?;
        let at = link.created_at.clone();
        link.created_at = created.entry(link.id).or_insert_with(|| at.clone()).clone();
        let action = if link.rev == 1 {
            LinkAction::Added
        } else if removed {
            LinkAction::Removed
        } else {
            LinkAction::Updated
        };
        out.push(HistoryEntry::Link {
            txn_id,
            at,
            actor,
            action,
            link,
        });
    }
    // Stable: within one txn the item revision precedes its link revisions.
    out.sort_by_key(HistoryEntry::txn_id);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        let mut s = Store::open_in_memory("test").unwrap();
        s.create_board(NewBoard {
            slug: "b".into(),
            name: Some("Board".into()),
            columns: Some(parse_columns("todo:To do,doing:Doing,done:Done")),
        })
        .unwrap();
        s
    }

    fn add(s: &mut Store, title: &str, status: &str) -> Item {
        s.create_item(
            "b",
            NewItem {
                title: title.into(),
                status: Some(status.into()),
                ..Default::default()
            },
        )
        .unwrap()
    }

    fn mv(s: &mut Store, id: i64, status: &str, before_id: Option<i64>) -> Item {
        s.patch_item(
            id,
            ItemPatch {
                mv: Some(Move {
                    status: status.into(),
                    before_id,
                }),
                ..Default::default()
            },
        )
        .unwrap()
    }

    fn order(s: &Store, status: &str) -> Vec<String> {
        s.board_with_items("b", false)
            .unwrap()
            .items
            .into_iter()
            .filter(|i| i.status == status)
            .map(|i| i.title)
            .collect()
    }

    #[test]
    fn append_only_enforced() {
        let mut s = store();
        add(&mut s, "x", "todo");
        for sql in [
            "UPDATE item_revs SET title = 'y'",
            "DELETE FROM item_revs",
            "UPDATE txns SET actor = 'z'",
            "DELETE FROM txns",
            "UPDATE board_revs SET name = 'n'",
            "DELETE FROM boards",
            "DELETE FROM items",
        ] {
            let err = s.conn.execute(sql, []).unwrap_err().to_string();
            assert!(err.contains("append-only"), "{sql}: {err}");
        }
    }

    #[test]
    fn edits_create_revisions_and_history() {
        let mut s = store();
        let it = add(&mut s, "first", "todo");
        assert_eq!(it.rev, 1);
        let it = s
            .patch_item(
                it.id,
                ItemPatch {
                    title: Some("renamed".into()),
                    note: Some("blocked on X".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(it.rev, 2);
        // no-op edit writes nothing
        let txns = s.max_txn().unwrap();
        let same = s
            .patch_item(
                it.id,
                ItemPatch {
                    title: Some("renamed".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(same.rev, 2);
        assert_eq!(s.max_txn().unwrap(), txns);

        let h = s.item_history(it.id).unwrap();
        assert_eq!(h.len(), 2);
        let HistoryEntry::Item { changes, .. } = &h[1] else {
            panic!()
        };
        let fields: Vec<&str> = changes.iter().map(|c| c.field.as_str()).collect();
        assert_eq!(fields, ["title", "note"]);
        assert_eq!(changes[0].from, "first");
        assert_eq!(changes[0].to, "renamed");
    }

    #[test]
    fn rank_only_changes_omitted_from_history() {
        let mut s = store();
        let a = add(&mut s, "a", "todo");
        let b = add(&mut s, "b", "todo");
        let b2 = mv(&mut s, b.id, "todo", Some(a.id));
        assert_eq!(b2.rev, 2);
        assert_eq!(order(&s, "todo"), ["b", "a"]);
        assert_eq!(s.item_history(b.id).unwrap().len(), 1);
    }

    #[test]
    fn stale_base_rev_conflicts() {
        let mut s = store();
        let it = add(&mut s, "x", "todo");
        s.patch_item(
            it.id,
            ItemPatch {
                base_rev: Some(1),
                note: Some("n".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let err = s
            .patch_item(
                it.id,
                ItemPatch {
                    base_rev: Some(1),
                    note: Some("m".into()),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(matches!(err, Error::Conflict(_)), "{err}");
    }

    #[test]
    fn column_removal_guard() {
        let mut s = store();
        let it = add(&mut s, "x", "doing");
        let without_doing = || BoardPatch {
            columns: Some(parse_columns("todo:To do,done:Done")),
            ..Default::default()
        };
        assert!(matches!(
            s.patch_board("b", without_doing()).unwrap_err(),
            Error::Conflict(_)
        ));
        s.patch_item(
            it.id,
            ItemPatch {
                deleted: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        let b = s.patch_board("b", without_doing()).unwrap();
        assert_eq!(b.rev, 2);
        // Restoring into a removed column is refused; with a move it works.
        let err = s
            .patch_item(
                it.id,
                ItemPatch {
                    deleted: Some(false),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(matches!(err, Error::Conflict(_)));
        let it = s
            .patch_item(
                it.id,
                ItemPatch {
                    deleted: Some(false),
                    mv: Some(Move {
                        status: "todo".into(),
                        before_id: None,
                    }),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(it.status, "todo");
        assert!(!it.deleted);
    }

    #[test]
    fn move_uses_midpoint_and_end() {
        let mut s = store();
        let a = add(&mut s, "a", "todo");
        let b = add(&mut s, "b", "todo");
        let c = add(&mut s, "c", "doing");
        assert_eq!((a.rank, b.rank, c.rank), (1.0, 2.0, 1.0));
        let c = mv(&mut s, c.id, "todo", Some(b.id));
        assert_eq!(c.rank, 1.5);
        assert_eq!(order(&s, "todo"), ["a", "c", "b"]);
        let a = mv(&mut s, a.id, "todo", None);
        assert_eq!(a.rank, 3.0);
        assert_eq!(order(&s, "todo"), ["c", "b", "a"]);
        // moving to the end when already last is a no-op
        assert_eq!(mv(&mut s, a.id, "todo", None).rev, a.rev);
        let d = mv(&mut s, b.id, "done", None);
        assert_eq!((d.status.as_str(), d.rank), ("done", 1.0));
    }

    #[test]
    fn move_rebalances_when_gap_exhausted() {
        let mut s = store();
        let a = add(&mut s, "a", "todo");
        let b = add(&mut s, "b", "todo");
        add(&mut s, "x", "todo");
        add(&mut s, "y", "todo");
        // Keep inserting directly after `a`, halving the gap until it underflows.
        for _ in 0..80 {
            let items = s.board_with_items("b", false).unwrap().items;
            assert_eq!(items[0].id, a.id);
            let m = items[2..]
                .iter()
                .find(|i| i.title == "x" || i.title == "y")
                .unwrap()
                .id;
            mv(&mut s, m, "todo", Some(items[1].id));
        }
        let items = s.board_with_items("b", false).unwrap().items;
        assert_eq!(items[0].id, a.id);
        assert!(items.windows(2).all(|w| w[0].rank < w[1].rank));
        assert!(s.item(b.id).unwrap().rev > 1, "b was never rebalanced");
        assert_eq!(s.item_history(b.id).unwrap().len(), 1);
    }

    #[test]
    fn links_add_dedupe_remove() {
        let mut s = store();
        let it = add(&mut s, "x", "todo");
        let l = s
            .add_link(it.id, "https://github.com/o/r/pull/1", Some("PR".into()))
            .unwrap();
        assert_eq!(l.kind, "github_pr");
        assert!(matches!(
            s.add_link(it.id, "o/r#1", None).unwrap_err(),
            Error::Conflict(_)
        ));
        let l2 = s
            .patch_link(
                l.id,
                LinkPatch {
                    base_rev: Some(1),
                    label: Some("renamed".into()),
                },
            )
            .unwrap();
        assert_eq!(l2.rev, 2);
        s.remove_link(l.id).unwrap();
        assert!(s.item(it.id).unwrap().links.is_empty());
        let h = s.item_history(it.id).unwrap();
        let actions: Vec<LinkAction> = h
            .iter()
            .filter_map(|e| match e {
                HistoryEntry::Link { action, .. } => Some(*action),
                _ => None,
            })
            .collect();
        assert_eq!(
            actions,
            [LinkAction::Added, LinkAction::Updated, LinkAction::Removed]
        );
        // re-adding after removal is allowed
        s.add_link(it.id, "o/r#1", None).unwrap();
    }

    #[test]
    fn create_item_with_links_is_one_txn() {
        let mut s = store();
        let before = s.max_txn().unwrap();
        let it = s
            .create_item(
                "b",
                NewItem {
                    title: "t".into(),
                    links: vec![
                        "https://globex.atlassian.net/browse/NEG-1".into(),
                        "https://x.sentry.io/issues/9/".into(),
                    ],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(s.max_txn().unwrap(), before + 1);
        assert_eq!(it.links.len(), 2);
        assert_eq!(it.status, "todo");
    }

    #[test]
    fn board_slug_rules_and_history() {
        let mut s = store();
        assert!(matches!(
            s.create_board(NewBoard {
                slug: "b".into(),
                ..Default::default()
            })
            .unwrap_err(),
            Error::Conflict(_)
        ));
        assert!(matches!(
            s.create_board(NewBoard {
                slug: "Bad Slug".into(),
                ..Default::default()
            })
            .unwrap_err(),
            Error::BadRequest(_)
        ));
        s.patch_board(
            "b",
            BoardPatch {
                name: Some("Renamed".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let h = s.board_history("b").unwrap();
        assert_eq!(h.len(), 2);
        let HistoryEntry::Board { changes, .. } = &h[1] else {
            panic!()
        };
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].field, "name");

        // Archived boards keep their slug; reuse requires renaming the old board first.
        s.patch_board(
            "b",
            BoardPatch {
                archived: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        let new = || NewBoard {
            slug: "b".into(),
            ..Default::default()
        };
        assert!(matches!(
            s.create_board(new()).unwrap_err(),
            Error::Conflict(_)
        ));
        s.patch_board(
            "b",
            BoardPatch {
                slug: Some("b-old".into()),
                ..Default::default()
            },
        )
        .unwrap();
        s.create_board(new()).unwrap();
        assert!(s.board("b-old").unwrap().archived);
        assert_eq!(s.board_history("b-old").unwrap().len(), 4);
    }

    #[test]
    fn link_duplicates_compare_identity() {
        let mut s = store();
        let it = add(&mut s, "x", "todo");
        s.add_link(it.id, "https://acme.sentry.io/issues/42/", None)
            .unwrap();
        for dup in [
            "https://acme.sentry.io/organizations/acme/issues/42/",
            "https://sentry.io/organizations/acme/issues/42/?project=1",
        ] {
            assert!(
                matches!(s.add_link(it.id, dup, None), Err(Error::Conflict(_))),
                "{dup}"
            );
        }
        // Same Jira key on a different port is a different site.
        s.add_link(it.id, "https://jira.example/browse/OPS-1", None)
            .unwrap();
        s.add_link(it.id, "https://jira.example:8443/browse/OPS-1", None)
            .unwrap();
        assert_eq!(s.item(it.id).unwrap().links.len(), 3);
    }

    #[test]
    fn slack_channel_names_show_on_links() {
        let mut s = store();
        let it = add(&mut s, "x", "todo");
        let url = "https://ws.slack.com/archives/C0123ABC/p1712345678123456";
        let link = s.add_link(it.id, url, None).unwrap();
        assert_eq!(link.channel_name, None);
        assert!(s.set_slack_channel("C0123ABC", " #ops-alerts ").is_ok());
        assert!(matches!(
            s.set_slack_channel("#ops", "x"),
            Err(Error::BadRequest(_))
        ));
        assert!(matches!(
            s.set_slack_channel("C1", "a\x1b]8;;x"),
            Err(Error::BadRequest(_))
        ));
        let named = |s: &Store| s.item(it.id).unwrap().links[0].channel_name.clone();
        assert_eq!(named(&s).as_deref(), Some("ops-alerts"));
        let hist = s.item_history(it.id).unwrap();
        assert!(
            hist.iter()
                .any(|h| matches!(h, HistoryEntry::Link { link, .. }
            if link.channel_name.as_deref() == Some("ops-alerts")))
        );
        s.set_slack_channel("C9", "unused").unwrap();
        let chans: Vec<_> = s
            .slack_channels()
            .unwrap()
            .into_iter()
            .map(|c| (c.channel, c.name, c.links))
            .collect();
        assert_eq!(
            chans,
            [
                ("C0123ABC".into(), Some("ops-alerts".into()), 1),
                ("C9".into(), Some("unused".into()), 0)
            ]
        );
        s.set_slack_channel("C0123ABC", "").unwrap();
        assert_eq!(named(&s), None);
    }

    #[test]
    fn delete_and_restore() {
        let mut s = store();
        let it = add(&mut s, "junk", "todo");
        let set = |s: &mut Store, deleted| {
            s.patch_item(
                it.id,
                ItemPatch {
                    deleted: Some(deleted),
                    ..Default::default()
                },
            )
            .unwrap()
        };
        assert!(set(&mut s, true).deleted);
        assert!(s.board_with_items("b", false).unwrap().items.is_empty());
        assert_eq!(s.board_with_items("b", true).unwrap().items.len(), 1);
        let restored = set(&mut s, false);
        assert!(!restored.deleted);
        assert_eq!(restored.status, "todo");
        let fields: Vec<Vec<String>> = (s.item_history(it.id).unwrap().into_iter())
            .filter_map(|e| match e {
                HistoryEntry::Item { changes, .. } => {
                    Some(changes.into_iter().map(|c| c.field).collect())
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            fields,
            [vec!["title", "status"], vec!["deleted"], vec!["deleted"]]
        );
    }

    #[test]
    fn hidden_columns_parse_and_default_status() {
        let cols = parse_columns("archived:Archived:hidden,todo:To do");
        assert!(cols[0].hidden && !cols[1].hidden);
        assert_eq!(cols[0].name, "Archived");
        let mut s = Store::open_in_memory("test").unwrap();
        s.create_board(NewBoard {
            slug: "h".into(),
            name: None,
            columns: Some(cols),
        })
        .unwrap();
        let json = serde_json::to_value(&s.board("h").unwrap().columns).unwrap();
        assert_eq!(json[0]["hidden"], json!(true));
        assert!(json[1].get("hidden").is_none());
        let it = s
            .create_item(
                "h",
                NewItem {
                    title: "x".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(it.status, "todo");
    }

    /// A v1 database (archived flag) migrates to a hidden "archived" column on open.
    #[test]
    fn migrates_v1_archived_items_to_hidden_column() {
        let dir = std::env::temp_dir().join(format!("brd-v1-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("brd.db");
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch(&format!(
                "{} PRAGMA user_version = 1;",
                include_str!("schema.sql")
            ))
            .unwrap();
            c.execute_batch(
                r#"
                INSERT INTO txns (id, at, actor) VALUES (1, '2026-01-01T00:00:00Z', 'cli'),
                                                        (2, '2026-01-02T00:00:00Z', 'cli');
                INSERT INTO boards (id) VALUES (1), (2);
                INSERT INTO board_revs VALUES
                  (1, 1, 1, 'one', 'One', '[{"key":"todo","name":"To do"},{"key":"done","name":"Done"}]', 0),
                  (2, 1, 1, 'two', 'Two', '[{"key":"todo","name":"To do"},{"key":"archived","name":"Old"}]', 0);
                INSERT INTO items (id, board_id) VALUES (1, 1), (2, 1), (3, 1), (4, 1), (5, 2);
                INSERT INTO item_revs (item_id, rev, txn_id, title, status, rank, archived) VALUES
                  (1, 1, 1, 'A', 'done', 1, 0), (1, 2, 2, 'A', 'done', 1, 1),
                  (2, 1, 1, 'B', 'done', 2, 0),
                  (3, 1, 1, 'C', 'todo', 5, 1),
                  (4, 1, 1, 'D', 'done', 3, 1),
                  (5, 1, 1, 'E', 'todo', 1, 1);
                "#,
            )
            .unwrap();
        }
        let s = Store::open(&path, "t").unwrap();
        let one = s.board_with_items("one", false).unwrap();
        let archived_col = one
            .board
            .columns
            .iter()
            .find(|c| c.key == "archived")
            .unwrap();
        assert!(archived_col.hidden);
        assert_eq!(archived_col.name, "Archived");
        let col = |key: &str| -> Vec<String> {
            (one.items.iter())
                .filter(|i| i.status == key)
                .map(|i| i.title.clone())
                .collect()
        };
        assert_eq!(col("archived"), ["A", "D", "C"]);
        assert_eq!(col("done"), ["B"]);
        // An existing "archived" column is reused and hidden, not duplicated.
        let two = s.board("two").unwrap();
        assert_eq!(two.columns.len(), 2);
        assert!(two.columns[1].hidden && two.columns[1].name == "Old");
        assert_eq!(s.item(5).unwrap().status, "archived");
        // History shows the archive and the migration's move.
        let h = s.item_history(1).unwrap();
        let HistoryEntry::Item { actor, changes, .. } = h.last().unwrap() else {
            panic!("expected item entry")
        };
        assert_eq!(actor, "migration");
        let got: Vec<(String, Value, Value)> = (changes.iter())
            .map(|c| (c.field.clone(), c.from.clone(), c.to.clone()))
            .collect();
        assert_eq!(
            got,
            [
                ("status".into(), json!("done"), json!("archived")),
                ("archived".into(), json!(true), json!(false)),
            ]
        );
        assert!(matches!(&h[1], HistoryEntry::Item { changes, .. }
            if changes.len() == 1 && changes[0].field == "archived"));
        let txns = s.max_txn().unwrap();
        drop(s);
        // Reopening doesn't migrate again.
        let s = Store::open(&path, "t").unwrap();
        assert_eq!(s.max_txn().unwrap(), txns);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn concurrent_first_open_migrates_once() {
        let dir = std::env::temp_dir().join(format!("brd-init-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("brd.db");
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let path = path.clone();
                std::thread::spawn(move || Store::open(&path, "t").map(|_| ()))
            })
            .collect();
        for h in handles {
            h.join().unwrap().unwrap();
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
