# ADR 0205 — Compare test evidence at one commit

An operator may retry a selection after adding fixtures or changing the
runner. A lower total failure count can hide a new failure, a skipped
case or a missing file. Report both complete selections and a separate
comparison of the files with repeatable collections.

## Connection

Add one optional `--test-baseline SHA256=/absolute/previous.jsonl`
alongside `--test-bundle` in setup or a direct server launch. Only that
combination enables the read-only `alchemi_test_changes` tool. All
existing tools still use the current bundle. In particular a damaged
baseline cannot hide current findings from an established session.
Keep scheduled verdicts, inbox contents and execution permissions intact.

Apply [the bundle limits](0204-test-bundles.md) independently to each
input. Validate both digests, reports and Git plans on every comparison.
Share a plan within a single call only when the exact ordered paths and
commit match. Require the same head and snapshot. Preserve hourly scope
and rotation checks. Setup probes the live server and checks both pins,
the commit and snapshot before rechecking the bytes and emitting settings.

## Reading the result

Join on the complete case-sensitive test path, regardless of report order
or grouping. Show the union in pages of 20 files, prioritizing new and
increased failures. Break ties in baseline order, followed by new files
in current order. Bind each cursor to the ordered pair of bundle digests,
the hourly generation when configured and the offset. Return both original
report digests and the names of changed runner settings. Never return
input names, external paths, diagnostic prose or setting values.

Count files on only one side separately. An absent attempt or a changed
repeat yields `incomplete`. A different framework, suite ID or collected
count yields `collectionChanged`. Neither contributes to matched totals.
Reject equal failure IDs with conflicting failure counts in a matched
collection. Count skips and failures from repeatable matched files even
when a verdict is unverified. Such files remain `unverified` in the
comparison. They cannot count as newly passing or newly failing.

For other matched files, distinguish new failures, recovery to a pass,
more or fewer failures, a changed failure set at the same count, and
the same pass or failure set. Failure IDs identify sets. They cannot
explain which individual cases moved or establish that a runner change
caused the difference. Use controlled fixture probes for case transitions.
No comparison promotes a verdict, proves a repair or grants replay.

## Verification and rollback

Run the 0204 suites. Test reordered reports, changed collections, skips,
lost coverage, equal counts with different failures, invalid pins and
stale pages. Verify both configuration formats and hourly rotation.
Remove the baseline option to disconnect comparison or use older builds.
