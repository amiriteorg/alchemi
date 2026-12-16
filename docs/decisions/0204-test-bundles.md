# ADR 0204 — Review one selection from multiple Python test runs

A project with more than 64 independent reports required multiple
connections. A passing subset could hide a failure in another subset.
The inventory also showed files as missing from each partial selection.

## Input and compatibility

Accept one optional `--test-bundle SHA256=/absolute/reports.jsonl` in
setup and the MCP server. It replaces the list of operator test pins.
The ordinary 64-report and 64-file limits remain unchanged. Preserve
the limits for scheduled, integration and comparison inputs.

Concatenate original compact reports with their final LF bytes. Use the
external file checks and the digest of the complete file before decoding
any records. Accept at most 16 MiB total, 1 MiB per record and 256
records covering at most 256 distinct test files. Reject blank lines,
missing final LF, ambiguous encodings, nested bundles, fixture probes,
original test replays, repeated selections and overlapping paths.
No report can tell the server which other files to open.

Retain the digest of every line including LF. Setup checks the ordered
digests through the real server, then validates the pinned file again
before emitting settings. Require the same commit, snapshot, 64 KiB path
budget and single Git plan as [ordinary evidence](0141-operator-evidence.md).
The plan supports up to 256 paths. Validate the entire selection on
each request, including pages with no relevant failures. Retain the
existing hourly scope and inbox checks. Digests do not prove provenance.
A digest filter on `alchemi_test_evidence` narrows only the report list.
Include the number of omitted reports. Never narrow validation or
selection totals. Unfiltered calls retain the original shape.
No new execution, publication or approval authority is implied.

## Missing prerequisites

For either operator source, `alchemi_test_prerequisites` groups repeated
missing input observations by the exact path and diagnostic kind.
Only include hints accepted by the selected report validator. Count
every repeated missing-file failure, including failures without a hint.
Distinguish files with diagnostic results from files without usable
observations. Preserve all original counts and verdicts.

Rank groups by affected test files, then by matched cases. Keep input
order for ties. Pages contain five groups and up to three examples per
group. Each example refers to the test, original report digest and
zero-based diagnostic index. Only the operator can look up the input
name in the receipt. Return fixed local suggestions. Never return input
paths, external paths, exception text or producer instructions.
Bind cursors to all ordered report digests, the summary, the hourly
generation when present and the offset. Shared paths are investigation
leads. Compare isolated runs before attributing a failure to a fixture.

## Verification and rollback

Run the [setup suites](0179-agent-report-setup.md), MCP evidence and
setup tests. Check a full 256-file selection, unmatched failures, late
inputs, stale cursors, changed pins and hourly rotation. To disconnect,
omit the bundle and regenerate settings. Older servers require separate
selections of at most 64 reports and files.
