---
name: brd
description: The user's list of tracks, tickets, PRs and on-call problems, joined from track docs, Jira, GitHub and Sentry. USE WHEN asked what is open or where something stands; when working on an item that is in brd; when a question about one needs the user; when changing its Jira ticket; or when recording an on-call problem.
---

# brd

`brd` lists the user's tracks, tickets, PRs and on-call problems. Status comes from docs, Jira, GitHub and Sentry, so don't
report progress in it. Start with `brd ls` or `brd show <ref>`; `brd --help` has the rest. The board comes from the nearest
`.brd` file; elsewhere pass `-b <board>` (`brd board ls`). Not all work is in brd: if nothing matches, carry on without it.

- `brd claim <ref>` while you work on an item, `brd release <ref>` when you stop. Leave an item that another session has claimed.
- `brd ask` is for what only the user can settle, not design or implementation choices. Carry on with your default if it is
  easy to undo; otherwise `brd wait`.
- `set`, `comment`, `ticket` and `push` change the team's Jira: use them only where you would be allowed to edit Jira directly.
  Always give `push` a ref; without one it writes every disagreement on the board.
- `brd ready` only when the user says that a PR is ready for approval.
- On-call items follow the on-call repo's `AGENTS.md`.
