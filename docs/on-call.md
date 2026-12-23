# Instructions for an on-call repo

Replaces the paragraphs about columns, notes and descriptions.

> Track items on the `on-call` board with `brd` (see the `brd` skill). Before adding an item, search existing ones,
> closed included (`brd ls --all <words>`). A recurrence is `brd seen <ref> --at <time> --where <region>` on the existing
> item, which reopens the question by itself when a linked Sentry issue fires after the close.
>
> Link the alert or Slack thread, the Sentry issue, the Jira issue and the PR; their state shows on the item, so don't
> restate it. Title an item by the problem: the mechanism in a few words, not the symptom, alert, adapter or ticket; for a support request,
> the customer's actual ask. Keep a one-off scoped to its customer, and claim no mechanism the investigation didn't confirm.
> The brief is at most 280 characters: what happens, to whom, and any workaround. Evidence goes on the Jira issue.
>
> `brd claim` what you investigate. `brd hold <ref> <who>` when someone else has to act, with `--until` when there is a date to look again. `brd ask`
> when the on-call has to decide, such as whether to file an issue. When on-call's part is finished, `brd close <ref> <outcome>`:
> `recorded PA-123` for a defect handed to the team, `fixed <PR>`, `answered`, `handed_off <who>`, or `no_action` for what healed itself. The on-call
> acknowledges it, and it leaves the list.
