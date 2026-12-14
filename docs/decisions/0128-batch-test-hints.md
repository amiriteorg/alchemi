# ADR 0128 — Collect Python test hints once per nightly review

## Decision

Repeated single-file traces reread Git objects and rebuild the graph
for each focus. A private operator batch can reuse the nightly input
and share one [embedded script search](0127-embedded-python.md) across
all Python files flagged by `testing.no-import`.

The CLI accepts `--embedded-python` on static `ci --nightly` only.
It resolves scripts against the reviewed files and their Python package
declarations. Visit each candidate test once for this search. Keep
deduplication and the first 50 sites per module in the same order as
a focused trace. Exclude self references. Do not feed any hints into
dependency edges, test selection, ranking, findings, repair or execution.
The original review, SARIF, digest and exit status stay unchanged.
Use the nightly snapshot ID. A standalone trace of the same commit
can include additional Swift inputs even when no Swift rule is active.
Compare per-module Python results at the same commit and validate each
snapshot against its own input selection.

## Private evidence

In the new CI directory, `python-hints.json` contains version 1,
`headCommit`, `snapshotId`, unverified behavior and a `modules` map.
Each key is a flagged Python path. Values use the single trace's
`embeddedPython` shape, including explicit zero counts. One line
importing two targets contributes a site to each. Bound the pass at
10,000 targets, 500,000 candidate imports and 2 MiB of serialized data.
An incomplete parse or failed supplemental pass produces an explicit
`unavailable: true` marker with no module claims.

Opt in on [the batch](0125-contract-batch.md) and reader together with
`--file-review --embedded-python`. Pass the new option only to static
inventory. Verify the commit and snapshot, the full target set, bounded
counts, order, safe paths and test membership in the nightly review.
Only publish after the [file review](0126-file-review.md) and the existing
identity, branch and completion checks. Never export snippets, identifiers
from imports, answers, commands or advice from the source.

Keep `hints/NAME.json` private. The record adds the project name, numeric
ID and hash of the exact file export. The summary row includes
`pythonSnapshotId` and `pythonHintsSha256`. The latter hashes the whole
hints file including its newline. The inbox validates these bindings
and every group before displaying anything from the hints file. Hashes
detect inconsistency. Only accept trusted operator exports.

## Failure and rollback

An unavailable requested export makes the batch or reader incomplete
(exit 2). Retain independent findings, test results and failed test
actions. An agent can omit the option to read the original file review.
A branch change withholds all stale results. Share just one project's
private files and its own summary and head rows. Omit the option at
both ends to roll back. No scheduled workers require changes.

Run the 0127 and 0050 suites. Compare individual and bulk traces and
the original CI artifacts. Test dirty working trees, empty matches,
unrelated test paths, changed bytes, missing exports and repeated
contract failures.
