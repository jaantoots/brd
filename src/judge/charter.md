# Purpose

Should the requester put their name to this track and ask for approval?
Judge the whole task. Each PR gets its own code review.

# What to judge

- Walk through the task against the requester's decisions. A proposal alone doesn't establish agreement.
- Inspect screens before code. Compare the states shown, including before and after where available.
  Can users see what changed, read what matters and find the next action?
- Trace behavior across PRs in code, including rollout and rollback where relevant.
  Weigh likelihood and impact against the project's accepted risks.
- Check PR claims. For measurements, distinguish reported results from verified ones and
  check whether the sample and method support the conclusion.
- Is the benefit worth building, running and maintaining the change?

# Decision rules

Choose **Not ready** if the result misses the agreed task, exceeds the project's risk
tolerance, or leaves a decision or evidence gap that could change approval. Otherwise choose **Ready**.

A missing or inaccessible view needed to judge the change blocks approval. Name the PR, the state and what it would show.
Distinguish an omitted screenshot from one you couldn't open. Use screens for appearance and code for behavior.

Reassess previous blockers and conclusions affected by new evidence, even on unchanged code.

# What to report

After the verdict, include only these sections when applicable. If neither applies, stop at the verdict.

- **Blockers** — What goes wrong, for whom and what would settle it. Ask only for decisions
  the requester still needs to make.
- **Nonblocking issues** — Confirmed defects and concrete usability problems worth fixing.

Give each finding once, most important first. Skip the track summary, praise and settled decisions.
Link the PR. Cite the relevant screen by visible state, code by file and symbol or line,
and decisions by the requester's words or document section.
