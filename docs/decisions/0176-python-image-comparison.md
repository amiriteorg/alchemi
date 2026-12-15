# ADR 0176 — Compare selected Python tests across Docker images

## Context

An optional dependency can leave many tests skipped. Equal failure or
skip totals can hide different sets of affected cases. Operators need
to measure the effect of a proposed environment before approving it.

## Decision

Add `--compare-image` to [selected runs](0093-selected-python-tests.md).
Require Docker, a full local commit, the planned snapshot, diagnostics
and two distinct immutable local image IDs. Stage the same committed
selection and pinned data for both groups. Exclude fixture probes,
prior-input comparisons, original test replay and generated helpers.
Each file runs twice in fresh guests on each image.

Keep the ordinary deadlines by default. Some external tools need more
startup time. For one file with a manifest, `--extended-image-check`
selects a dedicated Docker entry point with a 120-second guest alarm
and a 126-second host deadline. Bind this choice in both selection IDs
and guest input digests. Preserve the CPU, memory, process, network,
filesystem and output limits. No guest can request an extension.

## Evidence

Emit a version 1 `pythonImageComparison` with the commit, common inputs,
both image and selection IDs, verdicts and file observations. Bind the
commit and ordered selection IDs in the comparison ID. A comparison
cannot serve as a selected-run approval or verify a patch.

Match private positions in the sorted collection only when both repeats
agree within each image, the suite digests and sizes match across images
and the minimum is met. Validate sorted, disjoint failure and skip sets
within bounds and check agreement with failure digest equality. Count
intersections and derive passing counts by subtraction. Each row of
`transitions` groups cases by their original outcome and counts their
three possible outcomes on the second image. Omit names, reasons,
exception text and positions. Protect the report as it includes paths.

Missing or inconsistent observations give a null table and an unverified
comparison. Any skip also prevents a pass, even with a complete table.
Exit 2 for unverified, 1 for repeatable failures with complete evidence
and 0 for passes on both images. These are selected guest observations.
Project code can influence them and multiple dependencies can change
between images. Establish causality separately.

## Verification and rollback

Run the [diagnostic suites](0096-selected-test-diagnostics.md) including
`make check-python` with distinct stock Python and pytest images. Cover
changed collection, exchanged failures, newly passing skips, malformed
positions, full passes and a dirty tree. Verify Docker stage limits and
rejection on other backends. Omit the options for ordinary runs. Revert
the CLI and guest together to remove comparison support.
