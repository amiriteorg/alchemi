# ADR 0181 — Label the complete committed inventory

## Problem

The hourly brief samples twelve tasks. A developer can reproduce a
problem from the full inventory and still have no way to bring it to
the agent's attention. Even a confirmed finding can sit below five
higher priority reviews.

## Decision

Keep the [sampled format](0172-agent-review-feedback.md) as the default.
Combining branch setup, `--inventory` and `--feedback-template` creates
a private version 2 document. Probe the actual MCP tools first. Use one
additional bounded CLI inventory call to collect every location in
one pass. Require the same snapshot as the probe and recheck the brief
before writing. Keep the existing create-only and external path checks.

Bind decisions to repository, reviewed commit, snapshot ID and a SHA-256
digest of the validated compact inventory, including order and duplicates.
The digest detects drift. It does not authenticate the reviewer. Validate
the exact set of eligible rule, file and line combinations. Support up
to 10,000 entries in 5 MiB of canonical two-space JSON with a final newline.
Keep the four original rules and add `testing.zero-fallback` and
`testing.unchecked-snapshot` only in v2. Exclude new tasks, blockers,
ambiguous or unavailable locations and all other rules. Decline a full
template if the change sample cannot account for every new finding.

## Ranking

Connect with `--feedback` and either inventory flag. On each
`alchemi_next` request for a matching v2 file, replay the reviewed
commit with the [inventory checks](0173-agent-inventory.md). Recheck
the hourly brief and read decisions again after the working comparison.
Never use working locations to interpret feedback. Keep the unmodified
sample first for ties, then consider other distinct located inventory
tasks. Use fixed local guidance and preserve the existing rank tiers.
Apply the directory rule across eligible sites using one count per
decision, directory and rule. Do not export the operator's reasons.
Keep the raw inbox, inventory, gates and evidence unchanged.

A valid v2 queue returns at most five actions, the number remaining
after this page and an optional `nextCursor`. Repeat the focus and
send the token as `cursor`. Recompute the ranking each time. Bind the
offset to the full ordered actions and summary, including focus, review
generation, working snapshot and feedback totals. Tokens detect stale
pages and grant no permissions. The server holds no queue between calls.

Invalid or missing labels restore the original queue and report
`unavailable`. Changed heads or inventory digests report `outdated`.
A failed replay cannot supply full feedback. Setup rejects either
status and a continuation must restart. An invalid hourly brief still
fails the request. An operator can omit both flags to return to the
original queue or generate a new sampled file before rolling back.

## Verification

Run the 0172 suites, inventory and setup tests. Check a tail finding
in a file exceeding the sampled label size limit, repeated locations,
protected tasks, same-count drift, cursor invalidation, private paths,
dirty files, fallback and branch rotation. Compare raw inbox and
inventory responses before and after labels change.
