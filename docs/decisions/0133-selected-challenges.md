# 0133. Challenge a passing selection against independent examples

A passing selection can miss an incorrect result. A mutation can also leave
the specified behavior unchanged. The operator supplies two independent
inputs so we can distinguish these cases.

## Decision

`test-challenge` accepts a pinned, ordinary v1 Docker `run-tests --diagnose`
report for a full local commit and a separately pinned Python contract.
Both files must be outside the checkout. The operator supplies the socket
and the exact image ID for both checks. No report can choose a socket.
Recheck both digests and the commit before emitting results.

Reconstruct the original selection, including its import root, plugin mode,
minimum counts, diagnostics and data pins. Require the complete replayed
report to equal the approved report. Each test file must pass twice.
Use only the staged Python files for independent function calls. Fixtures,
shell inputs and image tools belong to the selected test harness. The
function guest receives arguments, with expected answers kept on the host.

Require 1–32 expanded value examples and at least one per requirement.
Reject test modules, unstaged modules, additional suites, timings, budgets,
expected exceptions, scaling, API scenarios and journeys. Every example
must pass twice on the unchanged commit. A failed control aborts the run.

Use the existing deterministic syntax sampler on the named implementation
modules. Apply each change separately in memory. Repeat the examples in
fresh guests. Only identical nonempty sets of wrong answers by case position
qualify for a test replay. An exception, changed protected argument, missing
result or unstable set leaves that trial unverified. An empty set also
leaves it unverified because the examples exposed no wrong output.

Each repeated test file must retain its original collection ID and count,
with no skips. Two passes for every file establish a gap in this selection.
A stable failure made up solely of assertion failures establishes detection
if all remaining files pass or meet the same detection criteria. Other
failures, unstable evidence or collection changes leave the trial unverified.

## Consequences

The private report identifies the commit, selection, pins, mutation site,
operator category and one-based positions in the expanded contract. It
omits source, inputs, outputs, test names, replacements and assertion text.
A null witness list means incomplete or inconsistent contract evidence.
An empty list means no output mismatch. A nonempty list with an unverified
outcome means the selected tests yielded inconclusive evidence.

The run costs up to two guest starts per example and per selected file for
the baseline and each sampled change. Default to two changes and cap at six.
This is opt-in and local. No project edits, new approvals, generated patches,
scheduled work or claims about unsampled tests follow from the result.
