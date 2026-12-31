-- Schema v8: what a reviewer made of an item, each run of it. Not versioned.
CREATE TABLE judgings (
  id      INTEGER PRIMARY KEY AUTOINCREMENT,
  item_id INTEGER NOT NULL REFERENCES items(id),
  at      TEXT NOT NULL,
  actor   TEXT NOT NULL,                    -- who asked for it
  model   TEXT NOT NULL,
  beat    TEXT NOT NULL,                    -- when it was last known to run
  ended   TEXT,
  steps   INTEGER NOT NULL DEFAULT 0,
  doing   TEXT NOT NULL DEFAULT '',         -- what the reviewer last said
  prs     TEXT NOT NULL DEFAULT '[]',       -- those it read, each with its head
  ready   INTEGER,                          -- its verdict; NULL without one
  text    TEXT NOT NULL DEFAULT '',         -- what it found, or why there is no verdict
  tokens  TEXT,
  cost    REAL                              -- in dollars, at the prices of then
);
CREATE INDEX judgings_item ON judgings(item_id);
-- What you had seen, which nothing has written since the facts took over.
DROP TABLE marks;
