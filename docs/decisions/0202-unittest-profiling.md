# 0202. Profile one committed unittest file

An absent result can mean a deadline, a process exit, an unavailable
image or a malformed reply. Raising the default time limit would hide
some of those gaps. Operators can request a separate comparison with
`run-tests --profile-unittest`. This is a diagnostic. It grants no
execution approval and produces no patch.

## Execution

Require Docker, one unittest file, a full commit ID, matching snapshot,
a pinned local image, a reviewed input manifest and `--diagnose`.
Run twice under the usual guest limit of 6 seconds, 30 with image tools
or 60 with explicitly enabled generated helpers. Then run twice with
a 120 second guest limit and a 126 second host deadline per attempt.
Use a fresh offline guest each time. Preserve the same committed inputs,
minimum count and temporary directory permissions in all four guests.
Only `--generated-helpers` allows executing temporary helpers. Keep
replays, probes and other comparisons separate.

In the longer runs measure elapsed time from unittest startTest to
stopTest with a monotonic clock. Include case setup and teardown. Exclude
discovery, imports, class and module fixtures and container startup.
Truncate each duration to whole milliseconds. Require an unambiguous
method code location in the selected file. Decorated or inherited
methods may point to a decorator or have no eligible location.

## Evidence

Bind the selection to the timing stage and the comparison ID to the
commit, selection IDs and both limits. Validate the private ordered
observations before grouping them by one-based method definition line.
Bound the reply to 64 KiB, the collection to 1024 timed cases and each
total to the guest budget and observed host time. Each case must have
the same line on both attempts. Release grouped counts and two elapsed
totals only after matching, passing profiled runs. Any observed ordinary
collection must match. Never export case names, ordered positions,
source, exception text or individual process output.

In `pythonTimingComparison`, `timing.lines` is null when the measurements
cannot be matched. Use the existing transition and verdict checks.
Incomplete comparisons exit 2 even if the longer runs pass. Complete
comparisons with failures exit 1. Two clean groups with aligned timings
exit 0. No result establishes the cause of an absent observation.
Candidate code runs in the measuring process, so timings can be misleading.
They are unsuitable as attestations or performance guarantees.

The [comparison reader](0178-python-comparison-evidence.md) checks the
report digest, snapshot, both groups, budgets, sorted lines, counts
and totals. With a passing profile and no repeated baseline failure,
agent advice points to the line with the largest smaller measurement
across the two runs if both reach one second. Ties use the first line.
Several cases can contribute to one line. Investigate it and rerun the
original selection before proposing a fix.
