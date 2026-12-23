-- Schema v4: state is derived from sources; see DESIGN.md "Storage".
ALTER TABLE board_revs ADD COLUMN sources TEXT NOT NULL DEFAULT '{}';

-- `status`, `note` and `rank` stay for the history of older revisions; new ones leave them empty.
ALTER TABLE item_revs ADD COLUMN waiting TEXT;
ALTER TABLE item_revs ADD COLUMN closed TEXT;
ALTER TABLE item_revs ADD COLUMN ticket TEXT;
ALTER TABLE item_revs ADD COLUMN doc TEXT;
ALTER TABLE item_revs ADD COLUMN pr TEXT;

DROP VIEW board_current;
CREATE VIEW board_current AS
SELECT b.id, r.rev, r.slug, r.name, r.columns, r.sources, r.archived, t.at AS updated_at
FROM boards b
JOIN board_revs r ON r.board_id = b.id
  AND r.rev = (SELECT MAX(rev) FROM board_revs WHERE board_id = b.id)
JOIN txns t ON t.id = r.txn_id;

-- What a local board's item goes by; the items there were keep theirs.
DROP TRIGGER items_no_update;
ALTER TABLE items ADD COLUMN number INTEGER;
UPDATE items SET number = id;
CREATE UNIQUE INDEX items_number ON items(number);
CREATE TRIGGER items_no_update BEFORE UPDATE ON items BEGIN SELECT RAISE(ABORT, 'append-only'); END;

DROP VIEW item_current;
CREATE VIEW item_current AS
SELECT i.id, i.number, i.board_id, r.rev, r.title, r.description, r.status, r.note, r.deleted,
       r.waiting, r.closed, r.ticket, r.doc, r.pr,
       (SELECT t1.at FROM item_revs r1 JOIN txns t1 ON t1.id = r1.txn_id
         WHERE r1.item_id = i.id AND r1.rev = 1) AS created_at,
       -- Bookkeeping by brd itself isn't a change to the item.
       COALESCE((SELECT MAX(t2.at) FROM item_revs r2 JOIN txns t2 ON t2.id = r2.txn_id
         WHERE r2.item_id = i.id AND t2.actor NOT IN ('migration', 'sync')), t.at) AS updated_at,
       t.actor AS updated_by
FROM items i
JOIN item_revs r ON r.item_id = i.id
  AND r.rev = (SELECT MAX(rev) FROM item_revs WHERE item_id = i.id)
JOIN txns t ON t.id = r.txn_id;

-- Occurrences, asks and answers. `body` is JSON, shaped by `kind`.
CREATE TABLE entries (
  id      INTEGER PRIMARY KEY AUTOINCREMENT,
  item_id INTEGER NOT NULL REFERENCES items(id),
  txn_id  INTEGER NOT NULL REFERENCES txns(id),
  kind    TEXT NOT NULL CHECK (kind IN ('seen', 'ask', 'answer')),
  ask_id  INTEGER REFERENCES entries(id),   -- answers only
  body    TEXT NOT NULL
);
CREATE INDEX entries_item ON entries(item_id);
CREATE UNIQUE INDEX one_answer ON entries(ask_id) WHERE kind = 'answer';
CREATE TRIGGER entries_no_update BEFORE UPDATE ON entries BEGIN SELECT RAISE(ABORT, 'append-only'); END;
CREATE TRIGGER entries_no_delete BEFORE DELETE ON entries BEGIN SELECT RAISE(ABORT, 'append-only'); END;

-- Changes seen at the sources: the activity feed.
CREATE TABLE remote_revs (
  id      INTEGER PRIMARY KEY AUTOINCREMENT,
  key     TEXT NOT NULL,
  at      TEXT NOT NULL,
  changes TEXT NOT NULL                     -- JSON Change[]
);
CREATE INDEX remote_revs_key ON remote_revs(key, at);
CREATE TRIGGER remote_revs_no_update BEFORE UPDATE ON remote_revs BEGIN SELECT RAISE(ABORT, 'append-only'); END;
CREATE TRIGGER remote_revs_no_delete BEFORE DELETE ON remote_revs BEGIN SELECT RAISE(ABORT, 'append-only'); END;

-- Below: caches and leases, not versioned.
CREATE TABLE remotes (key TEXT PRIMARY KEY, data TEXT NOT NULL, at TEXT NOT NULL);
CREATE TABLE source_state (
  board_id INTEGER NOT NULL REFERENCES boards(id),
  source   TEXT NOT NULL,
  at       TEXT,
  error    TEXT,
  PRIMARY KEY (board_id, source)
);
-- The `tracks.toml` beside the docs, as last read.
CREATE TABLE rules (root TEXT PRIMARY KEY, text TEXT NOT NULL);
CREATE TABLE me (source TEXT PRIMARY KEY, id TEXT NOT NULL, name TEXT NOT NULL);
CREATE TABLE claims (
  item_id INTEGER PRIMARY KEY REFERENCES items(id),
  actor   TEXT NOT NULL,
  session TEXT NOT NULL,
  place   TEXT NOT NULL,
  at      TEXT NOT NULL,
  beat    TEXT NOT NULL
);
CREATE TABLE marks (item_id INTEGER PRIMARY KEY REFERENCES items(id), at TEXT NOT NULL);
CREATE TABLE pushes (item_id INTEGER PRIMARY KEY REFERENCES items(id), wanted TEXT NOT NULL, left TEXT NOT NULL);
CREATE TABLE ops (
  id      INTEGER PRIMARY KEY AUTOINCREMENT,
  item_id INTEGER NOT NULL REFERENCES items(id),
  target  TEXT,                             -- ticket key, fixed when asked for; none for a create
  actor   TEXT NOT NULL,
  at      TEXT NOT NULL,                    -- when asked for
  tries   INTEGER NOT NULL DEFAULT 0,       -- attempts begun
  write   TEXT NOT NULL,                    -- JSON Write
  prior   TEXT,                             -- JSON Write: what the field held
  state   TEXT NOT NULL,
  error   TEXT,
  done_at TEXT
);
CREATE INDEX ops_item ON ops(item_id);
-- Items found to be the same work as another, which shows the entries made on them.
CREATE TABLE aliases (item_id INTEGER PRIMARY KEY REFERENCES items(id), into_id INTEGER NOT NULL REFERENCES items(id));
-- Bumped by every write, so open pages notice changes that make no txn.
CREATE TABLE pulse (n INTEGER NOT NULL);
INSERT INTO pulse VALUES (0);
