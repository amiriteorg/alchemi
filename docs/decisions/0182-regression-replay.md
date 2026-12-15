# ADR 0182 — Replay newly added Python regression tests

## Problem

A patch adds a test and the test passes. Would the same test have caught
the original problem? Replaying existing tests cannot answer this when
the file first appears in the proposed commit.

## Decision

Extend [selected Python tests](0093-selected-python-tests.md) with an
explicit local Docker comparison. Require distinct full Git commit IDs
and both test-plan snapshot IDs. The operator chooses the revisions,
reviews the new tests and selects their inputs. No ancestry is inferred.

Check the baseline Git tree for each requested path, including directories
and paths outside the source snapshot. Insert only the selected new test
files into the baseline in memory. Reject package initializers and pytest
collection setup as targets. Within the selected Python scope, require all
other recognized tests and helpers to match and at least one other Python
source to differ. Validate the same manifest, fixture bytes and input
bounds for both sides. A manifest can exclude unrelated tests. This mode
does not combine with package files, generated helpers, missing input
discovery or other comparisons.

Bind each guest request to its staged Python content. Use two fresh
guests per file per side and the existing private case comparison.
Require a stable nonempty collection, equal suite identity and count,
the requested minimum, no skips and consistent failure sets. For each
file require every baseline failure to be classified as an assertion
and accounted for by repeated locations in that file. Missing or partial
locations cannot establish this result. The candidate must pass all
cases. A passing control alongside a failing case is allowed.

Return a standalone v1 `pythonRegression` report. The comparison ID
binds the two commits, approved baseline snapshot and both selections.
The mixed snapshot has its own identity. Keep both runs visible even
when they cannot be compared. Withhold case deltas for unverified files.
The [CLI guide](../../README.md#check-a-new-regression-test) defines
outcomes and exit codes.

## Limits

Classification uses path conventions. An unrecognized helper can change
with the implementation. A location in a test can also represent an
exception converted to an assertion. Inspect the test and the full diff
before drawing conclusions. A distinguishing file does not establish
causality, adequate coverage or the correctness of a patch. Never
promote the report to an ordinary test approval or a repair proof.
No checkout, scheduled job, project setting or remote ref is changed.
