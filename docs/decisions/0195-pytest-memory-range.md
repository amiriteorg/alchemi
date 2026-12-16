# ADR 0195 — Measure memory pressure for selected pytest cases

## Problem

One test can lose a subprocess at 512 MiB. Running the whole file at a
higher limit can take longer and leave no complete evidence. Quiet
counters at that limit cannot establish a recovery. With the original
CLI, a conflict between the image and memory flags could also suppress
a required image option. The guest then refused the scoped memory
request and the operator received an empty comparison.

## Decision

Allow the [pytest range](0194-pytest-range.md) in either an extended
image comparison or an explicit [memory comparison](0177-python-memory-comparison.md).
Check the allowed mode before loading a repository. The modes remain
mutually exclusive. Reject helper comparisons, normal runs, unittest,
replays and probes. Preserve the required full commit, planned snapshot,
manifest, diagnostics, single test file and local Docker engine.

At 512 MiB and the operator's selected 1024 or 2048 MiB limit, each of
two fresh guests checks the full pytest collection before filtering.
Even an extra case outside the range invalidates the comparison. Preserve
the image, cgroup supervisor, one CPU, zero swap and 120-second deadline.
Bind the range after the memory limit in both guest and host selection
digests. Append the same range binding as 0194 to the memory comparison
fingerprint. Unscoped receipts retain their original format and IDs.

The optional `pytestRange` in a `pythonMemoryComparison` describes only
the selected cases. Use the same event, identity and verdict rules as
0177. Two failures with kills followed by two clean passes still return
exit 1. Incomplete evidence returns 2. A pass at both limits returns 0
for this selection only. Run the entire file independently before drawing
conclusions about the other cases.

The read-only agent checks the scope and preserves both observations.
For a repeated baseline failure with memory kills and incomplete results
under quiet higher-limit counters, it suggests inspecting process exits
and deadlines. For a full multi-case pytest file it can also suggest
isolating cases. It never grants execution or updates a budget.

## Verification and rollback

Run the 0177 and 0194 checks. Include drift outside the selected range,
stale pins, ordinary assertion failures, forged scopes, incomplete
trials and positive memory evidence. Withdraw scoped memory pins and
stop combining these flags before reverting the reader, CLI and guest.
