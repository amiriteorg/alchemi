# ADR 0194 — Compare part of a slow pytest file

## Problem

Installing an optional tool can turn hundreds of skips into expensive
integration tests. A full file can exceed the guest deadline before it
reports any outcomes. Selecting by position alone can silently compare
different cases if the two environments collect different suites.

## Decision

[ADR 0195](0195-pytest-memory-range.md) also permits this selection
in a supervised memory comparison.

Accept an inclusive `--pytest-range FIRST-LAST` with a lowercase SHA-256
`--pytest-suite-id` only for an [extended image comparison](0176-python-image-comparison.md).
Require one committed pytest file, a full commit, a matching snapshot,
diagnostics, an external input manifest and two distinct pinned Docker
images. Both bounds are canonical positive decimal u32 values within
the committed file. Keep the existing guest permissions, 512 MiB limit
and 120-second deadline. Collection still loads the entire file and
its fixtures. The range is a test filter, never a security boundary.

Obtain the suite ID from matching full-file collections on the original
image. The ID covers sorted case identities. The operator checks report
provenance and the commit separately. In each of four fresh guests,
check the complete collection after normal pytest collection hooks.
Reject duplicates, prior deselection, other files, unknown locations,
a mismatched collection or an empty range. Keep all cases whose pytest
location starts inside the range, including every parameter at that
location. Verify the retained identities before execution. Execution
can differ when earlier tests or fixtures are absent.

Apply the minimum test count and normal repeatability rules to the
selected suite. A skip keeps exit 2. A passing range only establishes
the observed cases. Never aggregate overlapping selections, use them as
whole-file proof or grant a scheduled rerun. Missing or unmatched trials
have no transition table. Names, parameters and raw output stay private.

Include `pytestRange` with `firstLine`, `lastLine` and `fullSuiteId`.
Bind `pytest-range/v1/<fullSuiteId>/<firstLine>-<lastLine>` into both
selection IDs and append it to the comparison fingerprint. Leave
unscoped IDs unchanged. The [MCP reader](0178-python-comparison-evidence.md)
checks the pinned report and comparison scope, reports the bounds and
replans the committed file. It cannot authenticate the original runner.

## Verification and rollback

Run the 0176 and 0178 checks plus `make check-pytest-asyncio` with
two pytest images. Exercise stale pins, empty ranges, parameters,
dirty worktrees, scope removal and read-only agent advice. To roll back,
withdraw scoped report pins and both flags before reverting the guest,
CLI and reader together. Existing full-file receipts need no migration.
