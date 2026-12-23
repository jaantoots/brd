---
name: brd
description: Coordinate work through brd, the user's list of work by status, joined from track docs, Jira, GitHub PRs and Sentry. USE WHEN starting or finishing work on a ticket, track, PR or on-call item; when you need a decision from the user while they are away; when changing a Jira status, priority, assignee, comment or description; when recording an on-call problem or its recurrence; or when asked what is open, what is next or who is working on what.
---

# brd

`brd` lists work by status, with what is true of each item. State comes from docs, Jira, GitHub and Sentry, so there is no status to
update: push the PR, link the ticket, and the item moves by itself. You say only what those can't.

Run `brd brief` first: it prints this branch's item, your claims, answers to your questions, and what is open.
A `<ref>` is `PA-1068`, `storefront#1177`, a doc's name, an item's number (`#86`), or `.` for the current branch's item.

| when | do |
|---|---|
| you start on an item | `brd claim <ref>`: it shows as in your hands. If another session has it, work on something else or ask; don't `--take` |
| you stop, done or not | `brd release <ref>` |
| only the user can settle it | `brd ask <ref> "question" -o "…" -o "…" --default 1`, then carry on with the default. `brd wait <ask>` blocks when you truly can't |
| someone else has to act | `brd hold <ref> "Ana" [--until 2026-12-24]` |
| a problem has no ticket or doc | `brd ls --all <words>` to check it isn't there, then `brd add "title" --brief "…" -l <alert or thread URL>` |
| it happens again | `brd seen <ref> "what differed" --at 2026-12-18T14:11:00Z --where EU` on the same item, never a longer brief |
| a local item is finished | `brd close <ref> fixed [PR]`, `recorded PA-123`, `answered`, `handed_off "Ana"`, `no_action` or `wont_do`. It stays in sight until the user has seen it |
| Jira should change | `brd set <ref> status\|priority\|assignee <value>`, `brd comment <ref> "…"`, `brd ticket <ref>` |
| the user says that PRs are ready for approval | `brd ready <ref>`, or `brd ready repo#n` for one. It is their decision, never yours to infer from green CI |
| docs, PRs and Jira may disagree | `brd drift`; `brd diff <ref>` shows it, `brd push <ref>` settles the fields |

- An ask is for what only the user can settle: what the product should do, its scope or priority, or something you can't
  reach. Its answer changes what you build. Say each option as what a person using the product would see differ. Don't ask to
  have a design or an implementation choice approved: decide it, and if a reviewer should know, say so in the PR.
- Writes reach the team's Jira at once. `set`, `comment`, `ticket` and `push` need the same authority as doing it in Jira.
- `brd push --description` replaces the ticket's text with the doc's opening. If it refuses because someone edited it in
  Jira, show the user `brd diff`; never `--force` on your own.
- A priority on an item with a doc is written to the doc's frontmatter as well; commit that file as you would any edit.
- A title names the problem or the ask, not the alert. A brief is at most 280 characters: what happens and to whom. Evidence belongs on
  the ticket.
