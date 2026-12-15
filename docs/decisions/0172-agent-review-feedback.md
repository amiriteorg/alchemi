# ADR 0172 — Local reviewer feedback for hourly agent advice

## Problem

The [five-action queue](0104-agent-next.md) can repeatedly recommend
investigating an intentional fallback. Someone who has checked that
case should be able to direct attention to another issue without
changing the next scan or certifying the behavior.

## Decision

Add optional feedback to the [hourly branch connection](0169-hourly-agent-setup.md).
The operator runs setup with `--feedback-template FILE` to create a
private version 1 document outside the project. As for settings, require
a successful read-only probe and check the same review again before
writing. Bind the document to the brief's repository and exact head.
Select only inventory tasks with a review priority, a usable head
location and a listed quality or testing rule. Each entry contains
`rule`, `file`, `line` and a decision. Start every decision at
`unreviewed`. Keep source, report prose, command arguments and free
text out. Reject duplicate locations for one rule.

The operator selects this file with `--feedback FILE`. Reject that flag
outside branch mode. Use the existing external file reader with the
64 KiB limit, a regular file, two-space JSON and a final newline.
Require exactly the current set of eligible sites, with one decision per
site. Recheck on every request. An unchanged scan at the same commit
can reuse the file. A new commit needs a new review. This conservative
limit avoids transferring an old judgment to a new line of code.

## Interpretation

Only `alchemi_next` uses these decisions. Keep refresh requests, blockers,
new findings, working changes and security reviews independent. Place
`confirmed` inventory items ahead of ordinary inventory. Keep individually
dismissed items at the end. Four distinct dismissals for the same reason,
rule and direct parent directory move unreviewed peers below ordinary
inventory but ahead of dismissed items. A confirmed example in that group
prevents this generalization. Never propagate between directories or
across revisions. Keep the queue size, omitted count, original inbox,
scanner configuration, verdicts and test evidence unchanged.

Report the ranking decision as `reviewState` where applicable. Summarize
counts by rule without forwarding the private reason for a location.
Precision is confirmed divided by confirmed plus false positives.
Intentional cases and coverage elsewhere are priority decisions and do
not enter that fraction. Return null for no classified examples. These
statistics describe only the operator's labeled sample. The brief
contains at most twelve tasks and is unsigned. Labels are local operator
input and cannot establish a fix or an unbiased measure of accuracy.

## Compatibility and rollback

Setup refuses to emit settings with invalid or outdated feedback. An
existing connection restores ordinary ranking and reports `unavailable`
or `outdated` on a failed read or changed head. It never uses a cached
decision. The underlying origin, ancestry, scope and age checks still
apply. No new MCP input or write tool is registered. Without the opt-in,
existing settings and response shapes are unchanged. Remove the flag
and its path before rolling back the server. Keep private decisions
outside source control and worker output.

## Verification

Run the 0104 and 0169 suites, including setup through the real stdio
client. Verify matching and mismatched feedback, changed commits, unsafe
files, ranking boundaries and the raw inbox before and after decisions.
