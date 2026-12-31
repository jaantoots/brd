---
name: brd
description: The user's list of tracks, tickets, PRs and on-call problems, joined from track docs, Jira, GitHub and Sentry. USE WHEN asked what is open or where something stands; when working on an item that is in brd; when a question about one needs the user; when a message from brd comes in; when changing its Jira ticket; or when recording an on-call problem.
---

# brd

`brd` lists the user's tracks, tickets, PRs and on-call problems. Status comes from docs, Jira, GitHub and Sentry, so don't
report progress in it. Start with `brd ls` or `brd show <ref>`; `brd --help` has the rest. The board comes from the nearest
`.brd` file; elsewhere pass `-b <board>` (`brd board ls`). Not all work is in brd: if nothing matches, carry on without it.

- `brd claim <ref>` when you start on an item, of any kind and as many as you work on, including one you created, such as a PR
  with no ticket. Don't claim what you only file for later. Keep it until its work is over, also while it waits for an approval
  or a merge: the claim is how updates reach you. Then `brd release <ref>`. Leave an item that another session has claimed.
- `brd ask` is for what only the user can settle, not implementation choices. Carry on with your default if it is
  easy to undo; otherwise stop there. It needs your claim on the item, and the answer comes to you as below.
  If the user settles it elsewhere, such as in this chat, or it no longer matters, record that: `brd answer <ask> "<what was decided>"`.
- `set`, `comment`, `ticket` and `push` change the team's Jira: use them only where you would be allowed to edit Jira directly.
  Always give `push` a ref; without one it writes every disagreement on the board.
- `brd ready` only when the user says that a PR is ready for approval, and `brd hide` only when they want an item out of sight.

## What brd tells you

While you have a claim, what happens on the item comes to you by itself. You needn't poll, and you can end your turn.
It comes from a monitor, in the desktop app as feedback from a hook, or as a message after `From brd:`, which all mean the same. What the
user did in brd can also come as a message of theirs, which names the item: `PA-12: I marked api#3 ready for approval`.

- `PA-12: you marked api#3 ready for approval`, `PA-12: you said: …`: "you" is the user, who did this in brd to reach you. It is
  their request, as good as typed here. Do it now, with what the repo's instructions say follows from it, and don't ask whether to.
- `PA-12: on GitHub, api#3 was approved`: take the next step that is yours. Fix failing CI and conflicts, answer threads and
  changes requested, and once all is merged do what the repo's instructions want done then. If nothing follows, say so in a line.
