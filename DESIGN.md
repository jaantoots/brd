# brd — local kanban board

Single binary `brd` (Rust): CLI + local HTTP server serving a Leptos (Rust/wasm) web UI.
One SQLite database holds many boards; each board defines its own columns.
All data is append-only: every edit writes a new revision, nothing is updated or deleted.

## Decisions

- **One binary, two front doors.** CLI subcommands open the SQLite DB directly (WAL mode,
  `busy_timeout`); `brd serve` runs the HTTP API + embedded web UI. The CLI never needs the
  server running. The server detects writes from the CLI by polling `max(txns.id)` every
  second and pushes an SSE event so open browsers refetch.
- **Snapshot revisions, not event sourcing.** Each entity has an identity table (immutable id)
  and a `*_revs` table where each row is a full snapshot. Current state = highest `rev`.
  History = consecutive snapshots diffed. `UPDATE`/`DELETE` are blocked by triggers.
- **Transactions group revisions.** Every mutation (one API call / one CLI command) creates
  one `txns` row (time, actor, optional message); every revision row references it. This
  gives an activity feed and the change signal for SSE.
- **Optimistic concurrency.** Mutations may carry `base_rev`; if it's not the current rev the
  write is rejected with 409. Omitted `base_rev` = last-writer-wins (CLI default).
- **Columns are keyed.** Item `status` stores the column `key`; renaming a column's `name`
  never touches items. Removing a column that still has non-deleted items is rejected (409).
- **Lifecycle states are columns; deletion is for junk.** A column can be `hidden`: it is left
  out of the board view and `brd ls` by default (e.g. "Archived", "Won't do"). Deleting an item
  is a soft delete (a revision with `deleted = 1`), hidden everywhere and restorable.
- **Links are structured.** Pasted URLs are parsed into a typed `ref`. Unrecognized URLs are
  kept as kind `url`. No external API calls (enrichment is out of scope for now).

## Storage

DB path: `--db` flag > `$BRD_DB` > `$XDG_DATA_HOME/brd/brd.db` (default `~/.local/share/brd/brd.db`).
Schema versioned with `PRAGMA user_version`. Timestamps are RFC 3339 UTC strings.

```sql
CREATE TABLE txns (
  id      INTEGER PRIMARY KEY AUTOINCREMENT,
  at      TEXT NOT NULL,
  actor   TEXT NOT NULL,           -- "web", or $BRD_ACTOR (default "cli") for CLI writes
  message TEXT
);

CREATE TABLE boards (id INTEGER PRIMARY KEY AUTOINCREMENT);
CREATE TABLE board_revs (
  board_id INTEGER NOT NULL REFERENCES boards(id),
  rev      INTEGER NOT NULL,
  txn_id   INTEGER NOT NULL REFERENCES txns(id),
  slug     TEXT NOT NULL,          -- unique among current boards, archived included (enforced in code)
  name     TEXT NOT NULL,
  columns  TEXT NOT NULL,          -- JSON Column[]
  archived INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (board_id, rev)
);

CREATE TABLE items (
  id       INTEGER PRIMARY KEY AUTOINCREMENT,
  board_id INTEGER NOT NULL REFERENCES boards(id)   -- immutable
);
CREATE TABLE item_revs (
  item_id     INTEGER NOT NULL REFERENCES items(id),
  rev         INTEGER NOT NULL,
  txn_id      INTEGER NOT NULL REFERENCES txns(id),
  title       TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',   -- markdown
  status      TEXT NOT NULL,              -- column key
  note        TEXT NOT NULL DEFAULT '',   -- free-form status block (markdown)
  rank        REAL NOT NULL,              -- order within column, ascending
  archived    INTEGER NOT NULL DEFAULT 0,   -- legacy (v1); always 0 from v2 on, kept for history
  deleted     INTEGER NOT NULL DEFAULT 0,   -- v2
  PRIMARY KEY (item_id, rev)
);

CREATE TABLE links (
  id      INTEGER PRIMARY KEY AUTOINCREMENT,
  item_id INTEGER NOT NULL REFERENCES items(id)     -- immutable
);
CREATE TABLE link_revs (
  link_id INTEGER NOT NULL REFERENCES links(id),
  rev     INTEGER NOT NULL,
  txn_id  INTEGER NOT NULL REFERENCES txns(id),
  kind    TEXT NOT NULL,           -- slack | jira | github_pr | sentry | url
  ref     TEXT NOT NULL,           -- JSON, shape per kind (below)
  url     TEXT NOT NULL,           -- canonical URL
  label   TEXT,
  removed INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (link_id, rev)
);

-- v3: display names for Slack channel IDs. A local directory, not versioned or append-only.
CREATE TABLE slack_channels (
  channel TEXT PRIMARY KEY,        -- e.g. C0123ABCDEF
  name    TEXT NOT NULL            -- without '#'
);
```

Every table gets `BEFORE UPDATE` and `BEFORE DELETE` triggers that `RAISE(ABORT, 'append-only')`.
Views `board_current`, `item_current`, `link_current` select the max-rev row per id.

Ranking: new items go to the end of their column (`max(rank)+1`). A move with `before_id`
takes the midpoint between that item and its predecessor. If the gap underflows (< 1e-9),
rebalance the column (new revisions, rank-only). Rank-only changes are omitted from history.

## Link kinds

Parsing lives in one Rust module, shared by CLI and API. A link's identity is kind + `ref`
(kind `url`: the canonical URL); a duplicate live link on the same item → 409. Host/site fields
keep a non-default port, and canonical URLs keep the original scheme and port (self-hosted).

| kind | accepted input | `ref` |
|---|---|---|
| `slack` | `https://<ws>.slack.com/archives/<channel>/p<16 digits>[?thread_ts=<ts>&cid=…]` | `{workspace, channel, ts, thread_ts?}` (ts as `"1712345678.123456"`) |
| `jira` | `https://<site>/browse/<KEY-123>`, `…?selectedIssue=<KEY>` | `{site, key}` |
| `github_pr` | `https://github.com/<owner>/<repo>/pull/<n>[/…]`, shorthand `owner/repo#n` | `{host, owner, repo, number}` |
| `sentry` | `https://<org>.sentry.io/issues/<id>/`, `https://<host>/organizations/<org>/issues/<id>/`, alert rules `…/alerts/rules/…/<id>/` | `{host, org, resource: "issue"\|"alert", id}` |
| `url` | anything else that parses as an http(s) URL | `{}` |

Canonical `url` strips tracking query params but keeps what's needed (`thread_ts`).

**Sentry short IDs.** Before a link is stored (CLI `add`/`link`, API create/add/parse-link), a
numeric Sentry issue id is looked up and replaced by its short ID: the link becomes
`…/issues/STOREFRONT-TS-2SJ/` with `ref.id` the short ID, so both forms of one issue share an
identity. The token is sentry-cli's (`SENTRY_AUTH_TOKEN`, else `~/.sentryclirc` `[auth] token`)
and is sent only to the configured server (`SENTRY_URL` / `[defaults] url`, default
`https://sentry.io`) or its org subdomains. Best effort: on any failure the link keeps the numeric
id, and displays show the resource ("issue") instead of the number.

**Slack channel names.** Slack URLs carry only the channel ID. Names come from the local
`slack_channels` table, set with `brd channel <id> <name>`; links return `channel_name` when one
is known. Displays use `#name`, falling back to "msg"/"thread".

## HTTP API

Bound to `127.0.0.1:7777` by default. JSON everywhere. Errors: `{ "error": string }` with
400 (bad input), 404, 409 (stale `base_rev`, duplicate link, slug taken, non-empty column removal).

```ts
type Column = { key: string; name: string; color?: string; wip_limit?: number; hidden?: boolean };
type Board  = { id: number; rev: number; slug: string; name: string; columns: Column[];
                archived: boolean; created_at: string; updated_at: string };
type Link   = { id: number; item_id: number; rev: number;
                kind: "slack" | "jira" | "github_pr" | "sentry" | "url";
                ref: Record<string, unknown>; url: string; label: string | null;
                created_at: string };
type Item   = { id: number; rev: number; board_id: number; title: string; description: string;
                status: string; note: string; rank: number; deleted: boolean;
                created_at: string; updated_at: string; updated_by: string; links: Link[] };
type Change = { field: string; from: unknown; to: unknown };
type HistoryEntry =
  | { type: "item"; txn_id: number; at: string; actor: string; rev: number; changes: Change[] }
  | { type: "link"; txn_id: number; at: string; actor: string;
      action: "added" | "removed" | "updated"; link: Link };
```

| method | path | body | returns |
|---|---|---|---|
| GET | `/api/boards` | | `Board[]` (non-archived; `?all=1` includes archived) |
| POST | `/api/boards` | `{slug, name, columns}` | `Board` |
| GET | `/api/boards/:slug` | | `{board: Board, items: Item[]}` (non-deleted items, hidden columns included; `?deleted=1` includes deleted) |
| PATCH | `/api/boards/:slug` | `{base_rev?, slug?, name?, columns?, archived?}` | `Board` |
| GET | `/api/boards/:slug/history` | | `{type:"board", txn_id, at, actor, rev, changes}[]` |
| GET | `/api/boards/:slug/activity` | | latest 100 `HistoryEntry & {item_id, item_title}` across the board |
| POST | `/api/boards/:slug/items` | `{title, description?, status?, note?, links?: string[]}` | `Item` (status defaults to first column) |
| GET | `/api/items/:id` | | `Item` |
| PATCH | `/api/items/:id` | `{base_rev?, title?, description?, note?, deleted?, move?: {status, before_id?: number \| null}}` | `Item` |
| GET | `/api/items/:id/history` | | `HistoryEntry[]` (oldest first) |
| POST | `/api/items/:id/links` | `{url, label?}` | `Link` |
| PATCH | `/api/links/:id` | `{base_rev?, label}` | `Link` |
| DELETE | `/api/links/:id` | | `Link` (appends a `removed` revision) |
| GET | `/api/parse-link?url=…` | | `{kind, ref, url}` (preview, no write) |
| GET | `/api/events` | | SSE; `event: change`, `data: {"txn_id": n}` on any new txn |

Everything else is served from the embedded web build (SPA fallback to `index.html`).

## CLI

Board resolution for item commands: `-b/--board` > `$BRD_BOARD` > nearest `.brd` file walking up
from cwd (contains a slug) > the only board, if exactly one exists. Item ids are global integers.
`--json` on read commands prints the API shapes above.

```
brd serve [--port 7777] [--open]
brd board new <slug> [--name N] [--columns "todo:To do,doing:Doing,done:Done"]
brd board ls
brd board show [<slug>]                    # columns + item counts
brd board columns <slug> <spec>            # replace column config
brd board rename <slug> <name>
brd board history <slug>
brd add <title> [-s status] [-d desc] [-n note] [-l url]...
brd ls [-s status] [--all (incl. hidden columns)] [--deleted] [--json]
brd show <id> [--json]
brd edit <id> [--title T] [-d desc | --edit (opens $EDITOR on description)] [-n note]
brd mv <id> <status> [--before <id>]
brd note <id> <text>
brd link <id> <url> [--label L]
brd unlink <link-id>
brd channel [<channel-id> <name>]          # list Slack channels in use, or name one ("" forgets)
brd rm <id> | brd restore <id>             # soft delete / undo
brd log <id>                               # item history
```

Column spec: `key:Name[:hidden]`, comma-separated. Default columns for `board new`: `todo:To do,doing:Doing,review:Review,done:Done`.

## Web UI (Leptos, client-side rendered, `web/`)

A separate crate (`brd-web`) compiled to wasm by `trunk`; it talks only to the HTTP API. API
shapes and link display text come from `brd-model`, shared with the store, server and CLI, so
SQLite and tokio stay out of the wasm build. Markdown is rendered with raw HTML shown as text.


- `/` board list + create board (slug, name, column editor).
- `/b/:slug` lanes per column with WIP count/limit; cards show title, note snippet, link chips
  (brand icon + short text: Jira key, `repo#n`, Sentry short ID, `#channel`; `brd ls` prints the
  same text as terminal hyperlinks); drag-and-drop to move/reorder; quick-add per column; text filter; toggles for hidden columns and deleted items.
- `/b/:slug/i/:id` item panel over the board: inline-edit title, markdown description
  (edit/preview), status select, note block, links (paste URL → parsed preview → add; remove;
  open), delete/restore, history timeline with field diffs.
- Board settings: rename, column editor (add/remove/reorder, color, WIP limit), board history,
  activity feed.
- Subscribes to `/api/events`; refetches on change. Sends `base_rev`; on 409 refetches and
  tells the user.
- Dev: `make dev-web` (`trunk serve` on :5173) proxies `/api` to `127.0.0.1:7777`. Release: `web/dist` is embedded into the binary.

## Migration v1 → v2 (archive → hidden column)

v1 had a per-item `archived` flag, used both for lifecycle ("done long ago") and for junk.
v2 adds `deleted` and hidden columns. The migration (one txn, actor `migration`) moves every
currently archived item into a hidden `archived` column ("Archived") on its board, adding the
column if the board lacks it, with a new revision `archived = 0, status = 'archived'` at the end
of that column. Old revisions keep `archived = 1`, so history shows what happened.

## Out of scope (for now)

Fetching live state from Slack/Jira/GitHub/Sentry, auth/multi-user, sync between machines.
