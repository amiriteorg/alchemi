# 0136. Prove an additional assertion for one selected Python test gap

## Decision

An agent can identify a missed mutation without seeing private examples.
Only an operator with the two pinned inputs, local Git objects, Docker
socket and exact approved image can use `test-strengthen`. The inputs and
sampling flags match [test-challenge](0133-selected-challenges.md). The
operator passes one mutation ID from the sample. The command recomputes
the ID, reproduces the approval, and requires the original suite to miss
the same repeatable contract violation on that change.

Use the first missed value example in contract order. The existing
[regression generator](0014-regression-tests.md) records the result
using only staged Python sources and the supplied arguments. Compare
the observation with the contract on the host. Require an unused root
filename in the commit and at the checkout. Stage the generated file in
memory and add its path to a private copy of the input manifest. Never
write the project, contract, selection report or manifest.

Repeat all contract cases on the original and mutated snapshots with
the test file present. Require the exact same mismatch positions. Replay
each original test file on both snapshots with the approved runner
options, minimum counts and fixtures. Require the same collection IDs
and counts and two passes without skips.

Run the new file separately with the same framework and a one-test
minimum. Require exactly one stable collected test. It must pass on the
original and fail on the mutation. Invert only the assertion and require
the opposite outcomes. Require both failures at the generated assertion
line with the assertion category. All four observations must agree over
two independent runs each.

## Output and limits

JSON is the default. Bind the report to the commit, selection, snapshot,
image, approved input digests, mutation ID, witness, generated file, test
collection and diff. Use the same length-prefixed SHA-256 `diffId` as
`strengthen`. Only `--format patch` prints the add-only diff, up to 64 KiB.
Recheck both pins and the destination before output. Return 0 for a proven
test or 2 without a diff on any unavailable or inconclusive evidence.

The proof covers exactly one mutation and explicitly selected test files.
It does not establish project-wide discovery, correct behavior on other
inputs or compatibility with unrelated working changes. Test authors can
detect the harness. A digest assertion can freeze incidental differences.
Treat the patch as private because arguments appear verbatim and the
digest could disclose a guessable value. Review ignore and discovery
rules before adopting a new root-level file.

Existing CLI reports and MCP permissions stay unchanged. Stop invoking
the command to roll back. Test with the 0133 suites and `make check-mcp`.
Check wrong IDs, altered pins, already detected changes, collection
interference, occupied paths, patch applicability, JSON privacy and both
reversed controls.
