# brd

A keyboard-driven list of work whose state is **read** from the places that already hold it:
track docs, Jira, GitHub and Sentry. brd stores only what none of them can: who is on an item right
now, what an agent needs from you, and work that has no ticket.

Single binary (Rust): CLI, HTTP server and embedded Leptos web UI over one SQLite database.

## Why it is shaped this way

- **No hand-kept status.** On the on-call board, 72 items took 109 column moves and 114 note edits.
  The notes restated linked state ("Recorded as PA-1059", "storefront#1127 awaits review"), an
  outcome ("No action: self-healed"), or who is being waited on. The first is read; the other two
  are structured. There are no columns and no status note.
- **Descriptive, not prescriptive.** An item shows the status its ticket has and the facts about it. brd doesn't
  say whose turn it is or what to do next: that judgement needs what only you know. An earlier version did, and
  one key acted on it, so a stray press wrote to Jira.
- **Not another thing to manage.** A synced board has no items of its own to keep up to date: they
  appear and close with their docs, tickets and PRs. What brd writes, it writes to the authority.
- **Reads are automatic; writes are explicit.** Sync never changes Jira or a doc. Every write is a
  key press or a command, checks that the value is still what you saw, and is kept until confirmed.

## Items and their sources

A **board** either holds its own items (on call) or takes them all from its **sources** (checkout redesign). Own items are
numbered, in one sequence over all boards; the others go by their ticket, doc or PR and have no number. A board that is
given sources keeps the items that link one ticket there, without the outcome they were closed with, and lets go of
the rest. An item joins, by key:

| source | read | supplies | brd writes |
|---|---|---|---|
| docs | the stage directories of a repo, frontmatter and status block | title, stage, priority, the PRs its status block names | the priority and ticket in the frontmatter |
| jira | one JQL search, REST v3 | ticket status, type, assignee, epic, comments | status, priority, assignee, title, comment, description, create |
| github | your PRs (one search) plus every PR a doc or link names | state, CI, review, threads, conflicts, stacking, labels | that a PR is ready for approval, by its label or by leaving draft; whether a PR of yours is a draft; what you say in a review |
| sentry | issues an item links | title, last seen, event count | nothing |
| exec | a configured command printing JSON lines | *signals*: small labelled states on an item | nothing |

Join rules: a doc and the ticket its frontmatter names are one item; a PR belongs to the ticket that its title, branch or
stack gives, in the order the rules say; an open PR of yours
with no key at all is an item itself, because not everything is a ticket, unless an item of another board links it. The doc wins over Jira for
title and priority, because Jira is its projection. An existing item with a single Jira link on a
synced board adopts that ticket.

The Jira search brings the label's open tickets and those resolved in the last 14 days; a board can set its own JQL.
Tickets that docs name are read however old they are. A ticket that has been on the board stays, and is read on every
sync. PRs closed longer ago than 14 days are read only when a doc or link names them.

A source implements one trait (`fetch(&Config, &[Ref]) -> Vec<Remote>`), and every remote has a
normalised shape in `brd-model`. Derivation reads only those shapes, never a source.

## Rules

How docs, tickets and PRs fit together is the team's agreement, not brd's, and other tools need it too. So it is a
file in the docs repo, `tracks.toml`, which brd reads on every sync: the stage directories, the frontmatter
fields, the Jira project and label, where a PR's ticket comes from, how a PR shows it is ready for approval, and the checks. [docs/tracks.toml](docs/tracks.toml) is
an example that the tests use.

- **A check is flat**: `on` one of a stage, `doc` or `started-epic`, it states one of `ticket`, `status`,
  `priority`, `title` and `description`. There is no expression language; a new kind of condition is code in each tool that reads the file.
- **What goes against a check quotes it**, in its own words, as the fact `differs`. brd offers a write only where the
  check has a `set` or the doc has the value, and never to open a closed ticket again.
- **No file, no checks.** A board without docs has none. A docs repo without a readable, valid file is an error of
  the docs source, and what was last read stands.
- **The Jira site, the GitHub org and the repos to watch stay in brd's own database.** A token goes to the site that is
  configured, so a file that others can push to must not name it.

## Status and facts

`derive(item) -> {status, facts}` is a pure function in `brd-model`, shared by server, CLI and UI. The list groups by
status, the last changed first. An epic isn't in it, nor counted as open: no work happens on the epic itself, and its tickets are
there. The list by epic (`v`) has them all, also those with nothing open, and a search finds them.

| status | when |
|---|---|
| ready for approval | every open PR that needs an approval is ready for it or has it, and there is one |
| in progress | the ticket is in progress or in review, which Jira moves between by itself, or closed with a PR still open |
| to do | the ticket's own status |
| open | no ticket: a local item, a PR without a key, a doc in a stage whose check says `ticket = "required"` |
| idea | no ticket: any other doc; folded |
| hidden | you put it out of sight, whatever else holds, and it hasn't closed; folded |
| closed | the ticket and all its PRs, the local item or the PR has ended; folded |

A fact is `{is, target, count}`. All that hold are shown, none is ranked as the one that matters, and none moves an item
to another group. `is:` filters by them.

| fact | true when |
|---|---|
| `question` | an agent's ask is open |
| `untold` | you said or did something for an agent, and no session has it |
| `refused` | Jira refused a write |
| `recurred` | a linked Sentry issue has fired since the item was closed or that was recorded |
| `waiting`, `due` | it waits on someone; the date it waited until has come |
| `differs` | something goes against a check |
| `merged` | every PR is merged and the item is open |
| `ci_failing`, `conflict`, `changes`, `threads`, `approved`, `ready`, `moved`, `pushed`, `review_asked`, `out`, `draft`, `stacked` | so for at least one open PR |

## Ready for approval

An approval is a person's word on the intent, not a code review, and whether a PR is ready for one is its author's decision. It is
recorded where the approver and everyone's tools can see it, so brd holds nothing of its own. How differs by repo, so
`[approval]` in `tracks.toml` says it: by a label, by leaving draft where that already asks other teams, or not at all, which
keeps a repo's PRs from holding up the rest of the item.

`m` in the UI and `brd ready <ref>` say it of your PRs the way each repo does: they put the label on those out of draft, or take
them out of draft. A commit written after the label shows as
`moved` until you have reviewed all of the PR's code; the label stays, as an approver's comments lead to commits too, and a
rebase doesn't count.

`D` and `brd draft <ref>` put any of your PRs in draft, or take them out of it with `--off`. Where leaving draft says that a PR is
ready, the session on the item is told that you marked it so; elsewhere nothing follows from it, and it isn't told.

## Reviewing code

An item's PRs are reviewed together, on one page: its PRs and the open one's files on the left, the code beside them. What you
have reviewed is yours and stays here; it says nothing to anyone, unlike ready for approval.

- **A mark is on a line, not a place.** A changed line's id is a hash of its path, side, text and the lines next to it. After a
  rebase or a force push only what is new is left, an edited line comes back with its two neighbours, and a change that is
  reverted and made again is still reviewed. Another option to `git diff`, or another way to hash, would unmark
  everything, so neither changes.
- **What is reviewed is out of the way, not out of reach.** `J` and `K` go through the files as listed. A reviewed one opens
  while you are on it, and is put away when you go to another or press Escape.
- **The code changes when you say so.** A push shows as `new code` on the page, and `g` reads it.
- **What is left is counted on the server**, also for PRs that aren't open, once you have begun them. `Pushed` is
  true when one has moved since you last had it open and has lines you haven't reviewed.
- **Code comes over git.** GitHub says which commit a PR is compared with, and both are fetched without history into a bare
  repo for each on GitHub, in `$XDG_CACHE_HOME/brd`. Your checkouts are only read, to open a line in an editor.
- **Threads and comments go to GitHub at once**, not as ops: they can't be recognised after a lost answer, so nothing is sent
  again without you, and the text stays in the prompt, dim, until it is there. A comment on lines and a verdict carry the head
  you looked at, and are refused once the PR has moved on.
- **Threads and checks are read again when the sync sees the PR change.** Only while checks run, or for a PR on no
  board, does an open page ask GitHub by itself, once a minute.
- **What is written there looks as on GitHub**: it is GitHub's own rendering, cleaned on the server. The newest comment comes
  first and a thread runs from its start; what is minimized is folded. Images of a private repo have addresses that last
  minutes, so they go through `/api/images` and are kept in the cache.
- **Any PR can be opened**, by its address. One that an item has opens with the item's others.

## Judging whether it is ready

`brd judge <ref>`, or `e` in the UI, has an independent reviewer say whether you should put your name to an item and ask for
approval. It judges the whole task, not each PR's code. Its verdict is one more thing to read: it changes no status and is no
fact. The list has its sign while a PR is open, dim once one has moved, and the session on the item is told.

- **It hears nothing from the session that did the work.** It gets the ticket or doc, what you answered in brd and wrote to the session
  on the item, with the questions you were answering, the PRs with their code and screenshots, and its own last verdict. There is no way
  to pass it a word. `src/judge/charter.md` says what it judges by, and `setup.md` what it finds where; both are compiled in.
- **It is Codex or Claude without anything of yours**: no config, memories or apps, no way to change the files it is given and no network.
  So its clones have all history and text, unlike those that the review page reads from, and are apart, in `$XDG_CACHE_HOME/brd/judge`. The
  log of each run is there too.
- **Codex unless you say otherwise**, as Claude more often did the work and could miss in it what it missed before. Both get the same
  charter and the same files, except the last verdict: each gets its own, so that neither leads the other.
- **Each run is asked for, and kept.** An earlier verdict isn't given again for the same code: the page has it, and says when a PR has moved
  since. That a session tried until it liked the answer shows.
- **A run says how far it is**, from the reviewer's own events: how long, how many commands and images, and what the reviewer last said. What it
  took is counted in tokens, and in dollars at the API's list price of then, also where a subscription pays.
- **The process that was asked runs it**, the server or the command, so restarting the server ends its runs. One that isn't heard of for 30
  seconds has died, and makes room for another; one that takes half an hour is stopped.

## Local state

- **Claim.** `brd claim <ref>` says a session is on an item, with its worktree. It is a lease: any brd
  command from that session renews it, as does `brd watch` for as long as the session is open, and it goes stale after 30 minutes. One live claim per item;
  taking over needs `--take`.
- **Ask.** For what only you can settle: what the product should do, its scope or priority, or something an agent can't reach.
  Not for approving a design or an implementation choice, which belong in review. `brd ask <ref> "question" -o A -o B --default A` puts a question with options in front of
  you. The default is what the agent proceeds on meanwhile. Only the session on the item can ask, as it is the one told the
  answer. What you settle elsewhere, or what no longer matters, the agent records with `brd answer`.
- **Nothing to mark as seen.** The facts say what needs you, and the list has what changed last first. What
  was pushed since you reviewed a PR is known from opening its code. A closed item leaves `brd ls`, unless it has a fact.
- **Waiting.** On whom, and optionally until when.
- **Hidden.** `H` puts an item out of sight: folded, and not counted as open. Closing ends that, so
  one opened again is back in the list. One whose doc or ticket is only missing for now stays hidden.
- **Outcome.** Closing a local item names one: `fixed`, `recorded`, `answered`, `handed_off`,
  `no_action`, `wont_do`. `recorded` needs a Jira link and `handed_off` needs a name, so the
  close says where the work went.
- **Occurrence.** `brd seen <ref> [--at T] [--where eu]` adds a dated line, instead of a description
  that grows with each recurrence. It also settles `recurred`, until the issue fires after that.
- **Said.** `i` in the UI and `brd tell <ref>` say something to the session on an item; see below.
- **Brief.** Only an item with no ticket or doc has one: what happens, in at most 280 characters. Evidence
  belongs on the ticket. Longer descriptions from before stay readable and can only be shortened.

## Telling the session on an item

Work outlives the turn that did it: a PR waits for an approval, then a merge. The session that did it knows most about what comes
next, so brd wakes that one, by its claim, rather than running a bot. A stale claim will do, until another session takes over.

- **An event says whose doing it is.** `you marked api#3 ready for approval` and `you said: …` are your requests; `on GitHub, api#3 was
  approved` is news. brd says no more: what follows from it, such as a post in Slack, is in the repo's instructions.
- **"You" is the UI, or a shell that isn't an agent's.** An agent that runs `brd ready` isn't told of it.
- **Few of them**, as each costs the session a turn. Of GitHub: approved, changes requested, more threads, failing CI, a conflict,
  merged and closed, in one line for all that a sync brings. Nothing about drafts, which the session is still working on. Of the reviewer: a verdict, unless the
  session asked for it itself and so has it.
- **Told once, and kept until then.** What you did without a session on the item shows as `no agent told`, and goes to the next one that
  claims it; `d` drops it. News doesn't, as the next session reads how things stand.
- **Claude Code** runs `brd watch` as a plugin's monitor, whose lines wake it. It marks them as not from you, so auto mode can refuse
  what you asked for. What you did is therefore typed into the session's herdr pane, and only what others did is printed. It is printed
  too where it can't be typed: outside herdr, or while the agent asks something. A draft in the prompt would be sent with it, so it is
  stashed first, and Claude Code puts it back. It holds one stash and loses a draft of a shell command, so then it is printed as well.
  That guards against accidents, not against a process that poses as you, which could type there itself.
- **Codex** gets a message from `brd serve`, by `codex queue`, which arrives as if you had typed it, so news in it
  follows a `From brd:`. A closed session has it when it is resumed.
- **Claude's desktop app** starts no plugin monitors. There the plugin's hook watches, from the end of a turn or a resume, and its
  exit wakes the session. The app closes a session that is idle for some 15 minutes, and with it the hook, so what happens later waits
  until you go on with it. A background task would keep it open, but it then shows as running all the time. Claude Code also stops
  after 8 such wakes without a message from you. Work that waits long is better off in a terminal.
- **A session that is cleared goes on** with what it had claimed. Its id changes and its monitor doesn't, so a hook notes which session
  each process is in.

## Starting an agent

`P` starts Claude or Codex on an item, in a new pane of its track's herdr workspace. brd keeps nothing of it: herdr shows the
agent, and the agent claims the item itself.

- **The preface only names the item** and the command that shows it. What to do is yours to say.
- **The prompt is in the agent's hands from the start**, as an argument read from the pane's environment. Pasted in later, it can be
  taken as the answer to something the agent asks as it opens.
- **It starts where the line said**, in that workspace's directory. If the workspace has changed since, nothing starts and the line says
  where it would be now.
- **The page chooses among agents, not commands.** What runs is fixed in brd, since a request that could name a command or a
  directory would be a way to run anything.

## Writing to Jira and GitHub

A write is an **op**, kept in the database until Jira confirms it: `queued → sending → done | failed`.
Its ticket is fixed when it is asked for. One process sends at a time, holding a file lock that ends with it, so an op
left `sending` was abandoned and the next sender settles it by what Jira shows. Before writing, the ticket is read; if the
field no longer holds the value the op started from, nothing is written and the op fails saying so. If the answer is lost, the
ticket is read again, and a new ticket is recognised by a property it was created with; nothing is resent without you. `u`
undoes a field change, unless someone has changed the field since. A description isn't undone from here, as markdown can't hold
all it may have had; Jira's history can.

A label on a PR is an op as well, with the PR as its target, and so is whether it is a draft. Either is so or not, so a lost answer is
settled by looking.

Two limits. Jira offers no conditional update, so an edit in the moment between that read and the write can be lost; its history
keeps it. And brd knows five states: where a workflow has several statuses in one, it moves a ticket only to the one
named so, and a colleague's move between them is not seen as a change.

**Projection.** What a ticket should say follows from the checks. The description is all of the doc but its title and
status block, which would soon be out of date, and a link to it. `brd diff` shows the difference and `brd push` (`=` in the UI) writes it. brd remembers the
description it last pushed: one that someone edited in Jira since is never overwritten without
`--force`, and the first push over a description brd did not write counts as such.

Where a check says that the doc is the description, `brd push` writes it with the fields once the doc has changed.
Elsewhere, and over someone's own words, that takes `--description`.

Links in it are pinned to a commit, as a doc moves between stages and is deleted once it is folded. That is the last
commit here that is on the default branch there; while the doc differs from it, the description can't be pushed. Another
commit alone is no difference. Jira holds 32,767 characters, and by some accounts counts its own format, which is up to
three times as long as the doc, so a long one ends at the last section that fits and says so.

## Storage

Append-only as before: `txns` groups revisions, `item_revs` and `board_revs` are full snapshots,
`link_revs` and `entries` (occurrences, asks, answers) only grow. Triggers refuse updates. Not versioned,
because they are caches or leases: `remotes` (last normalised fetch), `claims`,
`ops`, `events` (what sessions are told), `sessions`, `judgings` (each run of the reviewer), `rules` (the last read `tracks.toml`), `pushes` (last projected description), `aliases` (items that turned out to be one), `slack_channels`. Each change of a remote's
normalised state is appended to `remote_revs`, which is the item's activity feed.

DB path: `--db` > `$BRD_DB` > `$XDG_DATA_HOME/brd/brd.db`. A migration first writes
`brd.v<N>-backup.db` beside it.

**v3 → v4.** Columns become state: hidden columns and `done` close the item, with an outcome read from
its note where the note says one; `waiting` items wait. Notes leave the current item and stay in
`brd log`.

**v4 → v5.** Items can be hidden.

**v5 → v6.** `reviews` holds what you have reviewed of each PR. Not versioned, and never pruned.

**v6 → v7.** `events` holds what sessions are told, and `sessions` which one a process is in.

**v7 → v8.** `judgings` holds each run of the reviewer.

`marks`, what you had seen, is no longer used. A `brd watch` from before 31 December 2026 still reads it, and fails without it for as long as its
session is open, so it can go once none is left.

## Credentials

Jira: the site's `~/.netrc` entry (`creds::jira` is where a keychain lookup goes). GitHub: `$GH_TOKEN`, else `gh auth token`. Sentry: as sentry-cli. A token is sent only to
its own configured host over https, never follows a redirect, and is never logged or stored.

## HTTP API

`127.0.0.1` only. Requests with a non-loopback `Host`, or from another site or local port, are refused.
Sources are set only from the CLI, since an exec source is a command.

| method | path | |
|---|---|---|
| GET | `/api/boards` | boards with counts: open, ideas, questions |
| GET | `/api/boards/:slug` | `{board, rows: Row[], sync}`; `?all=1` adds what is closed with nothing to tell |
| POST | `/api/boards/:slug/items` | `{title, brief?, links?}` |
| POST | `/api/boards/:slug/sync` | fetch now |
| GET | `/api/items/:id` | `Row` plus doc text, description, comments, activity |
| PATCH | `/api/items/:id` | `{base_rev?, title?, brief?, waiting?, closed?, hidden?, deleted?}` |
| POST | `/api/items/:id/{release,seen,tell,untell,links}` | |
| POST | `/api/items/:id/{write,push,ticket,mark,draft}` | a field, what the checks and doc say, a new ticket, PRs ready for approval, PRs in draft or not |
| GET, POST | `/api/items/:id/prompt` | the agents that can start on it and where; `{agent, workspace, text}` starts one |
| POST | `/api/items/:id/judge` | start the reviewer; how it goes is in the item |
| POST | `/api/asks/:id/answer` | `{answer}` |
| POST | `/api/ops/:id/{retry,drop,undo}` | |
| GET | `/api/prs/:owner/:repo/:n` | a PR's diff and what you have reviewed of it; `?ahead=1` doesn't count as looking |
| POST | `/api/prs/:owner/:repo/:n/marks` | `{ids, on}`: lines reviewed, or no longer |
| GET, POST | `/api/prs/:owner/:repo/:n/talk` | description, conversation, threads and checks; say something there |
| GET | `/api/prs/:owner/:repo/:n/item` | the board and item that show it |
| POST | `/api/prs/:owner/:repo/:n/edit` | `{path, line}`: open it in your editor |
| GET | `/api/images/:name` | an image from a private repo, by its name in a comment |
| GET | `/api/blobs/:owner/:repo/:sha?path=` | a file's text in colour |
| GET | `/api/events` | SSE `change` |

## CLI

A `<ref>` is an item's number, a ticket key, `repo#n`, a doc's name, or `.` for the current worktree's branch.
Board: `-b` > `$BRD_BOARD` > nearest `.brd` file > the only board.

```
brd [ls] [filter…] [--all] [--json]      the list, by status
brd show|log|diff|open <ref>
brd add <title> [--brief T] [-l url]     brd edit <ref> [--title T] [--brief T]
brd link <ref> <url>                     brd unlink <link>
brd claim|release <ref>                  brd ask <ref> <q> [-o A]… [--default A]
brd answer <ask> <text|n>
brd tell <ref> <text>                    brd watch             what happens on this session's items
brd seen <ref> [text] [--at T] [--where W]
brd hold <ref> <who> [--until DATE]      brd resume <ref>
brd close <ref> <outcome> [KEY|url|who]  brd reopen <ref>
brd hide|unhide <ref>                    out of sight until it closes
brd set <ref> status|priority|assignee <value>
brd comment <ref> <text>                 brd ticket <ref>      create the ticket for a doc
brd ready <ref|repo#n> [--off]          mark its PRs ready for approval
brd draft <ref|repo#n> [--off]          put its PRs in draft, or take them out
brd push [<ref>…] [--description] [--dry-run]
brd drift                                exit 1 when docs, tickets and PRs disagree
brd review [<ref>|<url>|.]                its PR's code, in the browser
brd judge [<ref>] [--with claude]         is it ready for your name; without an item, all runs and their cost
brd sync                                 brd brief             context for an agent session
brd board new|ls|show|sources|rename     brd serve
```

## Web UI

A list and panels; nothing floats. Rows are one line: status, key, priority, title, PRs, who, age, and the facts the PR
marks don't show. Panels tile beside or under the list: the item the cursor is on, and a command line at the bottom,
where filtering, pickers, help and asks happen, and which shows what was done last. Everything has a key and icons carry
the meaning, with words on hover and in `?`.

- **Text is data or a label.** Data is shown as its source has it. A label is a few fixed words, and an icon replaces it where one
  can; the words are on hover and in `?`. brd makes no sentence of the two, neither in a row, a tooltip nor a message:
  what was done reads as the item, a sign and the value.
- **One set of colours for tickets and PRs.** Grey not started, blue in progress, violet ready for approval, green through,
  amber unsettled (a question, a conflict, changes requested, a disagreement), red failed, teal an agent. Each state
  has its own shape too.
- **No key writes to Jira or GitHub by itself.** Space only shows the item or puts it away. A field has its own key, whose choices only
  highlight; the line then says `To do → In progress` and Enter writes it. `=`, `m`, `D` and `R` show what they would write first,
  and `e`, which costs money, asks.
- **Keys act on what you saw.** The digits and Enter on a choice are ignored, with a blink, for 400 ms after what they act on
  changed by itself, and the second press of a double press is ignored too. Held keys only move and scroll. A reply
  belongs to its question: if that was answered meanwhile, nothing is sent and the text stays. A row that the
  filter hides can't be acted on.
- **The cursor stays on its item**, also when that moves to another group.
- **What can't be undone is shown first.** A new ticket and a description are previewed before they are
  written; the line says when `u` takes the last change back.
