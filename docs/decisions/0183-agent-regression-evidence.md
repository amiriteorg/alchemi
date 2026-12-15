# ADR 0183 — Show agents what a new regression test caught

## Context

A developer runs [new tests on two implementations](0182-regression-replay.md)
in disposable guests. The agent working on the change needs to distinguish
a missing assertion from a failing fix. The baseline does not contain
the new test file, so a baseline location must resolve in the candidate.

## Decision

Use the existing [comparison pins](0178-python-comparison-evidence.md)
and [setup probe](0179-agent-report-setup.md). A v1 `pythonRegression`
report is an additional accepted input. Existing image and memory reports
keep their original shapes. All reports must share a candidate commit
and snapshot. Different comparisons may use different baseline commits.
Keep the limits of 16 reports, 1 MiB per report and 64 file entries.

Replan the union of candidate test paths on every read. For each
regression report, invoke `test-input-review --regression` with its exact
external path, operator digest and full candidate commit. The agent cannot
choose those values. Recheck the digest in Rust, validate the original
scope and rebuild both Git snapshots and the baseline with the new tests.
Share the runner's selection preparation, including fixture checks, input
budgets and Python content binding. Require both selection IDs and the
comparison ID. Check both groups' line numbers against the candidate test.
This mode never constructs a runner or opens an engine endpoint.

On a match, the CLI exits 0 and emits the two commit IDs, comparison ID,
report digest and `inputsMatch: true`. Rejections exit 2 without a report.
This establishes input identity only. MCP separately checks the two
attempts, diagnostic counts, repeated locations, collection identity,
failure set consistency, transitions, per-file outcomes and overall
verdict. Incomplete evidence stays unverified. Operators remain responsible
for the provenance of the report. Static reconstruction cannot authenticate
a guest or recover private case positions.

## Delivery

Return both observed groups and fixed advice. Use `before` for the older
implementation with the added tests and `after` for the candidate.
Only repeated trials provide counts and locations. Keep arbitrary diagnostic
text, input lists, case names and external paths out of results. An
`alchemi_next` location refers to the new test at head. Use the existing
ranking and grouping across overlapping comparisons. Keep independent
test failures visible even when the new tests distinguish the change.
A stale or invalid comparison set cannot establish a fix or grant execution.

## Verification and rollback

Exercise the CLI input review, real Docker comparisons, offline
incomplete evidence, setup and stdio tests. Change both source identities,
an image, a fixture, line numbers and verdicts. Rotate a reviewed commit
and confirm that previous advice disappears. Keep the 0131, 0178 and
0182 gates. Remove the regression report pins and regenerate client
settings to roll back. No persistent format migration or worker change.
