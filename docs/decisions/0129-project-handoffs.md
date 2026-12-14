# ADR 0129 — Private project handoffs

## Decision

Replace manual filtering of [batch output](0125-contract-batch.md) with
an optional `--handoffs` flag. It implies `--file-review`. It can include
[Python hints](0128-batch-test-hints.md). Keep the original aggregate
and publish its generation link only after all requested files exist.
There is no new background process, remote delivery or repository write.

Under `handoffs/ID/`, create independent regular files from the same
validated records as the aggregate. Use mode 0700 for directories and
0600 for files. Use the numeric ID from the pinned plan. Preserve the
original relative paths for the brief, receipt, file review and hints.
An unavailable tip or changed revision gets metadata only. Incomplete
runtime evidence can still accompany a current static brief.

The local `metadata/heads.json` has one entry. The local version 1
`metadata/summary.json` contains scope `handoff`, the batch timestamp,
one repository row, the exit code computed for just that row, an
`embeddedPython` boolean and `digests`. The latter maps `brief` and
`tests` to SHA-256 of their exact bytes including the final newline,
or null when absent. Never include the parent plan digest or sibling
rows. File review and hint hashes retain their original definitions.

## Reader

Use the [standalone reader](../../README.md#give-each-agent-its-own-review)
with an absolute external directory. Allow only `--json` and
`--all-files` alongside `--handoff`. Resolve the directory once.
Reject nested directory links. Require a fresh single-project summary
and map, a matching local GitHub origin and the reviewed HEAD before
and after collecting evidence. JSON follows the queue schema with
source `handoff` and an additional `checkoutCommit`. The freshness
window is two hours with one minute of clock skew.

Withhold mismatched evidence. A missing or changed receipt cannot
erase independent review findings. Missing supplemental files cannot
erase failed tests. The queue retains its exit codes. A scope mismatch
returns 2 with no report. A static blocker can coexist with reader exit
0. Use the operator batch status for gating.

The files require trusted private transport. Hashes detect inconsistent
copies. They do not authenticate the producer. Git metadata identifies
the checkout locally. It cannot prove remote ownership, freshness on
GitHub or the contents of a dirty working tree. Existing MCP readers
can consume the separate brief and receipt under their own checks.

## Verification and rollback

Run the ADR 0067 suites. Compare each handoff with its aggregate row,
including the failed case, corrected commit and incomplete sibling.
Exercise origin and revision changes, stale generations, mixed receipts,
links and altered scopes. To roll back, omit the flag, stop distributing
directories and use the original operator queue.
