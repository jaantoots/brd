-- Schema v7: what the session on an item is told. Not versioned.
CREATE TABLE events (
  id      INTEGER PRIMARY KEY AUTOINCREMENT,
  item_id INTEGER NOT NULL REFERENCES items(id),
  at      TEXT NOT NULL,
  actor   TEXT NOT NULL,                    -- who did it, or the source it was seen at
  text    TEXT NOT NULL,
  told    TEXT                              -- the session that has it
);
CREATE INDEX events_item ON events(item_id);
CREATE INDEX events_untold ON events(item_id) WHERE told IS NULL;
-- The session each Claude Code process is in, which /clear and /resume change.
CREATE TABLE sessions (
  pid INTEGER PRIMARY KEY,
  id  TEXT NOT NULL
);
