# ADR 0159 — Check that pytest discovers a proposed regression

## Decision

An [adopted test](0150-test-adoption.md) can pass explicit replay and
still be missing from the project's normal collection. Accept
`--verify-pytest-discovery` on JSON adoption requests with an approved
pytest selection. Require the exact child, reviewed diff, regenerated
test and existing repeated selection controls first. This separate
operator choice expands the scope to the pinned project's tracked tree.
Neither the worker nor the agent readers enable it automatically.

Read regular Git blobs from the parent, including configuration and
`conftest.py`. Keep executable bits. Reject unsafe paths, symlinks,
gitlinks and snapshots over 10,000 files including the new test,
4 MiB per blob or 64 MiB per encoded request. Reconstruct the verified
child with the exact generated file. For the third snapshot replace
just the original module after matching its bytes to the mutation input.

## Execution

Run each snapshot twice in fresh offline Docker guests using the pinned
image. Use the approved Python import root and optional asyncio plugin.
Disable plugin autoload and the pytest cache. Run pytest without path
arguments. Project hooks, fixtures and module imports can execute code
inside the guest. Keep the existing restricted temporary filesystem.
There is no dependency installation, host checkout mount or Git metadata.
Limit the guest to a 30 second alarm, the Docker stage to 36 seconds
and the observation to 4 KiB.

After collection, record sorted node ID digests before filtering the
execution list. Run no test bodies on the parent. Select only the
generated case at its expected path on each other snapshot. Require a
nonempty baseline, exactly one extra case, identical retained IDs and
a stable expanded collection. Require complete setup, call and teardown
with a pass on the child and an assertion failure at the generated line
on the mutation. Reject collection errors, skipped collectors, duplicate
IDs, deselection, unexpected phases or disagreement between attempts.

## Evidence and limits

On success add `adoption.pytestDiscovery` with counts, suite digests,
attempt count and outcomes. Keep test IDs, guest output, private examples
and patches out of discovery results. Retain the selected-suite counts
and the existing unverified behavior and repair status. An incomplete
check exits 2 without a receipt. A missing case suggests reviewing
`testpaths` and `python_files` before [choosing a directory](0158-regression-directories.md).

This measures collection under the pinned image and configuration.
The guest runs untrusted project code that can influence observations.
An actual CI command may use different arguments, dependencies or
plugins. The receipt cannot establish a full suite pass, validate the
intended behavior or authorize a scheduled selection.

## Verification and rollback

Run the 0158 and 0048 suites plus the CLI discovery unit tests.
Cover a committed search directory with a conflicting dirty checkout,
an ignored root proposal, a discovered nested proposal, an unrelated
failing test and changed identities with matching counts. To roll back,
omit the flag and check the project's isolated CI command independently.
