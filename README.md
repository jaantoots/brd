# brd

A keyboard-driven list of work, by status, with what is true of each item now. State is read
from track docs, Jira, GitHub and Sentry; brd keeps only what they can't: who is on an item, what an agent needs
decided, and work without a ticket. [DESIGN.md](DESIGN.md) says how and why.

```
make install                 # needs trunk, and rustup's cargo first on the PATH
brd serve --open             # http://127.0.0.1:7777, `?` for the keys
```

On macOS, `make agent` has launchd run the server instead: from login on, and again if it dies. Stop any `brd serve` of your own
first, as it has the port. After that `make install` also restarts it, and `make restart` does only that. It logs to
`~/Library/Logs/brd.log`. A tool that the server runs (`gh`, `codex`, `claude`, `herdr`, an editor) has to be on the `PATH` in
[com.jaan.brd.plist](com.jaan.brd.plist); run `make agent` again after a change there. To remove it:

```
launchctl bootout gui/$(id -u)/com.jaan.brd && rm ~/Library/LaunchAgents/com.jaan.brd.plist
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

## Reviewing PRs

`C` on an item, or Enter on one of its PRs, opens the code. `r` marks a hunk as reviewed and goes to the next, `R` a file and
`A` all of them, `]` and `[` go to the item's next and previous PR, and `?` has the rest. It needs git 2.44 and `gh`, signed in.

`O` opens any PR by its URL or `repo#n`, also one on no board, and so does `brd review <url>` in a shell; without
an argument it is that of the current branch.

## Judging whether an item is ready

`e` on an item, or `brd judge <ref>`, has Codex judge whether its PRs do what was asked and are ready for your approval request. Tab in the prompt, or
`--with claude`, has Claude do it instead. It takes a few minutes and some dollars' worth of tokens. The item shows how far it is, then the
verdict, and every earlier one; `brd judge` alone lists all runs with what they cost. It needs `codex` or `claude`, signed in.

## Signals from anything else

An `exec` source is a command that prints JSON lines, each a small state on an item:
`{"item": "<key, repo#n, doc, id or branch>", "name": "…", "state": "ok|busy|bad", "url": "…"}`. For example, which branch each local dev server runs:

```json
{"exec": [{"name": "dev", "command": "./app-dev status | awk '$2~/^[0-9]+$/ && $5!=\"-\" && $3!=\"-\" {s=\"busy\"; if($3==\"up\")s=\"ok\"; if($3==\"CRASHED\")s=\"bad\"; printf \"{\\\"item\\\":\\\"%s\\\",\\\"name\\\":\\\"%s :%s\\\",\\\"state\\\":\\\"%s\\\"}\\n\",$5,$1,$2,s}'"}]}
```

## Agents

`skills/brd` is a skill for Claude Code and Codex: link it into their skills directories, `~/.claude/skills` and `~/.agents/skills`. In
Claude Code it is also a plugin, which starts each session with `brd brief`. A session is told apart by the agent's own id for it, for another
agent `$BRD_SESSION`, and `$BRD_ACTOR` names the agent otherwise than `claude` or `codex`.

The session that has claimed an item is told what you do about it, such as `m` or an answer, what you say to it with `i`, and
what changes on its PRs. Claude Code watches for that itself, and in herdr what you did is typed into its pane, so that it counts as
yours in auto mode. Codex needs `brd serve` running, with `codex` on its path. What should follow, say in the repo's `AGENTS.md`: "When the user marks a track's PRs ready for approval, post the review request."
Codex's sandbox has to allow writes to the database's folder: add `~/.local/share/brd`, as a full path, to `writable_roots` under
`[sandbox_workspace_write]` in its config.

### Starting one from the list

`P` prompts a new agent on the item under the cursor, in [herdr](https://herdr.dev). It gets a pane in the workspace whose
label is the track's name or a phrase of it ("shared assistant" for "The shared assistant holds checkout turns"), else its epic's or
its board's. Without one, a board with docs gets a new workspace; for another board, open one named after the board where its
agents should work.

Tab chooses Codex, Claude as it is signed in, or Claude as another account: each directory in `~/.claude-auth` is one, made by
signing in with `CLAUDE_SECURESTORAGE_CONFIG_DIR` set to it.
Your shell starts it, so an alias of `claude` or `codex` applies, with the flags it adds.

## Moving from the kanban version

The first command run with this version migrates the database, after writing `brd.v3-backup.db` beside it. Restart any
running `brd serve`: the old one can't read the new schema. `brd mv` and `brd note` are gone and say what to use instead, so update
agent instructions that name them; [docs/on-call.md](docs/on-call.md) has the text for an on-call repo.
