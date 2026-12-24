-- Schema v6: what you have reviewed of a PR's code. Not versioned.
CREATE TABLE reviews (
  pr    TEXT PRIMARY KEY,
  seen  TEXT NOT NULL,                      -- the head when you last had it open
  head  TEXT NOT NULL,                      -- the head that the counts are of; '' before the first
  total INTEGER NOT NULL,
  left_ INTEGER NOT NULL,
  lines TEXT NOT NULL,                      -- ids of the changed lines at `head`
  marks TEXT NOT NULL                       -- ids you have reviewed, at any head
);
