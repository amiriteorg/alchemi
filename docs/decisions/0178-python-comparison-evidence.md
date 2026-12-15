# ADR 0178 — Read Python comparisons from an agent

## Context

An operator can compare [images](0176-python-image-comparison.md) and
[memory limits](0177-python-memory-comparison.md) for the same file.
The [independent evidence reader](0141-operator-evidence.md) requires
disjoint paths. An agent needs the paired results and the original
failure when recommending a change.

## Decision

Accept up to 16 startup arguments of the form
`--python-comparison SHA256=/absolute/report.json`. Register the
read-only `alchemi_python_comparisons` tool with empty input only when
configured. Keep approvals, sockets, commands and replay separate.
Trust the operator to establish provenance and protect the pins.

On each read require each original compact report outside the checkout,
at most 1 MiB, with its exact digest. Require one commit and snapshot,
unique comparison IDs and at most 64 total file entries. Recompute the
comparison ID from the domain, commit and ordered selection IDs.
Validate each selection's diagnostics, attempts and verdict. Check
test paths, suite identity, minimum, row and column counts and failure
set consistency for each transition table. Check the memory assessment
against the two limits, event pairs and verdicts. Incomplete evidence
cannot support a passing comparison.

Replan the union of selected test paths at that commit using the trusted
CLI. Reject the entire set on any discrepancy. This checks local snapshot
identity. The reader cannot reconstruct private case positions, prove
the reported settings were used or authenticate the runner.

Return test paths, grouped failure locations, identifiers, controls,
repeated outcomes and fixed advice. Omit diagnostic prose, external
paths and input names. Keep each comparison separate. Several controls
may describe the same cases. A kill can affect any process in the guest.
Preserve the baseline verdict even when all higher-limit attempts pass.

## Agent handoff

Only attach `pythonComparisons` to a fresh inbox at the same commit.
On invalid evidence emit `python-comparisons-unavailable` and preserve
the scheduled results. Historical reads remain independent of inbox
age. In the five-action queue group comparison advice by file. Link all
comparison IDs for that file with the leading observation first. Use
only that observation's count. No comparison changes the working tree,
the scheduled verdict, test permissions or `verifiedPatch`.

## Verification and rollback

Run the 0141 suites including `make check-mcp`. Exercise overlapping
reports, changed bytes, conflicting counts and assessments, missing
snapshots, stale briefs and a failed scheduled selection. Remove the
startup arguments to disable the reader. No persisted data changes.
