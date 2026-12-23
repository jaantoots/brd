# brd

A keyboard-driven list of work, by status, with what is true of each item now. State is read
from track docs, Jira, GitHub and Sentry; brd keeps only what they can't: who is on an item, what an agent needs
decided, what you have seen, and work without a ticket. [DESIGN.md](DESIGN.md) says how and why.

```
make install                 # needs rustup and trunk
brd serve --open             # http://127.0.0.1:7777, `?` for the keys
```

## Boards

`echo '<json>' | brd board sources <slug> --set` says where a board's items come from. Run `brd sync` once to fill it.

A board whose items are a repo's track docs and their tickets:

```json
{
  "docs": {"root": "~/w/spec"},
  "jira": {"site": "acme.atlassian.net"},
  "github": {"org": "acme", "repos": ["api", "web"]}
}
```

The docs repo says the rest in `tracks.toml` at its root: which directories hold docs, the frontmatter fields, the Jira project
and label, how a PR finds its ticket, and what should hold between them. Copy [docs/tracks.toml](docs/tracks.toml) and edit it.

`repos` are those whose open PRs are items even without a ticket. A board of local items needs only
`{"jira": {"site": …, "project": …}, "github": {"org": …}}`, for the live state of what they link and for creating tickets.

Tokens come from where they already are: `~/.netrc` for Jira, `gh auth token`, `~/.sentryclirc`.

## Signals from anything else

An `exec` source is a command that prints JSON lines, each a small state on an item:
`{"item": "<key, repo#n, doc, id or branch>", "name": "…", "state": "ok|busy|bad", "url": "…"}`. For example, which branch each local dev server runs:

```json
{"exec": [{"name": "dev", "command": "./app-dev status | awk '$2~/^[0-9]+$/ && $5!=\"-\" && $3!=\"-\" {s=\"busy\"; if($3==\"up\")s=\"ok\"; if($3==\"CRASHED\")s=\"bad\"; printf \"{\\\"item\\\":\\\"%s\\\",\\\"name\\\":\\\"%s :%s\\\",\\\"state\\\":\\\"%s\\\"}\\n\",$5,$1,$2,s}'"}]}
```

## Agents

`skills/brd` is a skill for Claude Code and Codex: link it into their skills directory. `$BRD_ACTOR` names the agent, and a
session is told apart by `$BRD_SESSION` or Claude Code's own session id. `brd brief` prints what a session should know, and suits a
`SessionStart` hook.
Codex's sandbox has to allow writes to the database's folder: add `~/.local/share/brd`, as a full path, to `writable_roots` under
`[sandbox_workspace_write]` in its config.

## Moving from the kanban version

The first command run with this version migrates the database, after writing `brd.v3-backup.db` beside it. Restart any
running `brd serve`: the old one can't read the new schema. `brd mv` and `brd note` are gone and say what to use instead, so update
agent instructions that name them; [docs/on-call.md](docs/on-call.md) has the text for an on-call repo.
