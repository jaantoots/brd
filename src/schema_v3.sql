-- Schema v3: display names for Slack channels (links carry only the channel ID).
-- A local directory, not versioned: renaming a channel is not a board change.
CREATE TABLE slack_channels (
  channel TEXT PRIMARY KEY,
  name TEXT NOT NULL
);
