-- Schema v1. Every table is append-only; see DESIGN.md.

CREATE TABLE txns (
  id      INTEGER PRIMARY KEY AUTOINCREMENT,
  at      TEXT NOT NULL,
  actor   TEXT NOT NULL,
  message TEXT
);

CREATE TABLE boards (id INTEGER PRIMARY KEY AUTOINCREMENT);
CREATE TABLE board_revs (
  board_id INTEGER NOT NULL REFERENCES boards(id),
  rev      INTEGER NOT NULL,
  txn_id   INTEGER NOT NULL REFERENCES txns(id),
  slug     TEXT NOT NULL,
  name     TEXT NOT NULL,
  columns  TEXT NOT NULL,
  archived INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (board_id, rev)
);

CREATE TABLE items (
  id       INTEGER PRIMARY KEY AUTOINCREMENT,
  board_id INTEGER NOT NULL REFERENCES boards(id)
);
CREATE INDEX items_board ON items(board_id);
CREATE TABLE item_revs (
  item_id     INTEGER NOT NULL REFERENCES items(id),
  rev         INTEGER NOT NULL,
  txn_id      INTEGER NOT NULL REFERENCES txns(id),
  title       TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  status      TEXT NOT NULL,
  note        TEXT NOT NULL DEFAULT '',
  rank        REAL NOT NULL,
  archived    INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (item_id, rev)
);

CREATE TABLE links (
  id      INTEGER PRIMARY KEY AUTOINCREMENT,
  item_id INTEGER NOT NULL REFERENCES items(id)
);
CREATE INDEX links_item ON links(item_id);
CREATE TABLE link_revs (
  link_id INTEGER NOT NULL REFERENCES links(id),
  rev     INTEGER NOT NULL,
  txn_id  INTEGER NOT NULL REFERENCES txns(id),
  kind    TEXT NOT NULL,
  ref     TEXT NOT NULL,
  url     TEXT NOT NULL,
  label   TEXT,
  removed INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (link_id, rev)
);

CREATE TRIGGER txns_no_update BEFORE UPDATE ON txns BEGIN SELECT RAISE(ABORT, 'append-only'); END;
CREATE TRIGGER txns_no_delete BEFORE DELETE ON txns BEGIN SELECT RAISE(ABORT, 'append-only'); END;
CREATE TRIGGER boards_no_update BEFORE UPDATE ON boards BEGIN SELECT RAISE(ABORT, 'append-only'); END;
CREATE TRIGGER boards_no_delete BEFORE DELETE ON boards BEGIN SELECT RAISE(ABORT, 'append-only'); END;
CREATE TRIGGER board_revs_no_update BEFORE UPDATE ON board_revs BEGIN SELECT RAISE(ABORT, 'append-only'); END;
CREATE TRIGGER board_revs_no_delete BEFORE DELETE ON board_revs BEGIN SELECT RAISE(ABORT, 'append-only'); END;
CREATE TRIGGER items_no_update BEFORE UPDATE ON items BEGIN SELECT RAISE(ABORT, 'append-only'); END;
CREATE TRIGGER items_no_delete BEFORE DELETE ON items BEGIN SELECT RAISE(ABORT, 'append-only'); END;
CREATE TRIGGER item_revs_no_update BEFORE UPDATE ON item_revs BEGIN SELECT RAISE(ABORT, 'append-only'); END;
CREATE TRIGGER item_revs_no_delete BEFORE DELETE ON item_revs BEGIN SELECT RAISE(ABORT, 'append-only'); END;
CREATE TRIGGER links_no_update BEFORE UPDATE ON links BEGIN SELECT RAISE(ABORT, 'append-only'); END;
CREATE TRIGGER links_no_delete BEFORE DELETE ON links BEGIN SELECT RAISE(ABORT, 'append-only'); END;
CREATE TRIGGER link_revs_no_update BEFORE UPDATE ON link_revs BEGIN SELECT RAISE(ABORT, 'append-only'); END;
CREATE TRIGGER link_revs_no_delete BEFORE DELETE ON link_revs BEGIN SELECT RAISE(ABORT, 'append-only'); END;

-- Current state: the max-rev row per entity, with created/updated metadata from txns.
CREATE VIEW board_current AS
SELECT b.id, r.rev, r.slug, r.name, r.columns, r.archived,
       (SELECT t1.at FROM board_revs r1 JOIN txns t1 ON t1.id = r1.txn_id
         WHERE r1.board_id = b.id AND r1.rev = 1) AS created_at,
       t.at AS updated_at
FROM boards b
JOIN board_revs r ON r.board_id = b.id
  AND r.rev = (SELECT MAX(rev) FROM board_revs WHERE board_id = b.id)
JOIN txns t ON t.id = r.txn_id;

CREATE VIEW item_current AS
SELECT i.id, i.board_id, r.rev, r.title, r.description, r.status, r.note, r.rank, r.archived,
       (SELECT t1.at FROM item_revs r1 JOIN txns t1 ON t1.id = r1.txn_id
         WHERE r1.item_id = i.id AND r1.rev = 1) AS created_at,
       t.at AS updated_at, t.actor AS updated_by
FROM items i
JOIN item_revs r ON r.item_id = i.id
  AND r.rev = (SELECT MAX(rev) FROM item_revs WHERE item_id = i.id)
JOIN txns t ON t.id = r.txn_id;

CREATE VIEW link_current AS
SELECT l.id, l.item_id, r.rev, r.kind, r.ref, r.url, r.label, r.removed,
       (SELECT t1.at FROM link_revs r1 JOIN txns t1 ON t1.id = r1.txn_id
         WHERE r1.link_id = l.id AND r1.rev = 1) AS created_at
FROM links l
JOIN link_revs r ON r.link_id = l.id
  AND r.rev = (SELECT MAX(rev) FROM link_revs WHERE link_id = l.id);
