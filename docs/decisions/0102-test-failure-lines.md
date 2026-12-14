# ADR 0102 — Locate repeated failures in committed tests

## Decision

An agent investigating a large test file needs a place to start. Add
`--failure-lines` to [selected diagnostics](0096-selected-test-diagnostics.md).
Require `--head` and `--diagnose`. Bind the option to the selection ID
and guest request digest. Leave ordinary reports and digests unchanged.

The selected Python guest examines the exception traceback in memory.
Use the deepest frame whose filename exactly matches the staged test.
For an external helper this can identify the call site. Ignore cases
without a matching frame. Count a failing parent once. When subtests
disagree on the location, omit that parent's line. A failure without a
location still contributes to the verdict and category totals.

Include the location in the assignment digest for every failed identity,
including those beyond the display limit. Return only the first 16
groups by line and category. Each group has a one-based line, a fixed
category and a positive count. Withhold test names, paths from frames,
tracebacks, messages, inputs and source text. The CLI checks bounds
against the actual staged test, unique groups, line ordering and counts
per category. Require matching assignments and observations in two fresh
guests. A missing requested group list or invalid row invalidates the
attempt. An empty list is valid. Guest evidence is diagnostic and a
project running in the test interpreter can misreport it.

## Agent contract

With this option, the v1 report includes `failureLines: true` and
`diagnostics.lines` only for repeated observations. The operator pins
the report as usual. The [scheduler](0100-scheduled-selections.md)
and MCP rechecks use that choice. Validate the structure and totals
and compare the repeated baseline locations against the approval.
The CLI checks actual source length. The reader relies on the trusted
producer for that check. Keep receipts outside the project.

In each MCP file summary use the test path with `locations.commit`
and `locations.lines`. [Original replay](0101-selected-original-tests.md)
uses the approved revision for both `original.controlLocations` and
`original.locations`, even when the implementation is newer. A line
moving between commits alone does not establish a new failure.

## Verification and rollback

Run the 0101 suites plus the failure_lines CLI and selected MCP tests.
Cover both Python frameworks, ambiguous subtests, an external helper,
a dirty checkout, invalid rows and original replay. Refresh prebuilt
guests before opting in. Roll back by regenerating the approved report
without the option, updating its digest and refreshing scheduled results.
