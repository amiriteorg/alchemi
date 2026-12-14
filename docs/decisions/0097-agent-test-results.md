# ADR 0097 — Give agents selected test evidence and bounded rechecks

## Decision

An agent needs the reviewed revision, remaining failures and a way to
repeat a check. Use the existing [diagnostic output](0096-selected-test-diagnostics.md)
as the operator's approval record. No additional policy file or service
is needed. Treat the report as a trusted operator assertion. Its digest
binds the approved bytes and cannot establish who generated it.

With an absolute `--test-report` and `--test-report-sha256`, register
`alchemi_test_results`. Each call reads a regular file outside the
checkout, capped at 1 MiB. Require the original compact v1 CLI JSON
including the final newline. Validate both observations, collection
and failure digests, category totals, file statuses and overall verdict.
Require a full commit and replan every listed file at that commit with
the trusted CLI. Check the resolved commit, snapshot ID and all paths.
The working tree can differ. The report describes historical results.
Never copy guidance from the input. Supply fixed local instructions
from the validated categories. Only repeated observations contribute
to totals. Skips and insufficient collection stay unverified.

## Optional execution

A separate immutable `--test-image` and absolute `--test-docker-socket`
enable `alchemi_recheck_tests` for Docker reports with that image.
They cannot enable the generic audit or patch runtime. Pin an optional
`--test-candidate` at startup. Otherwise repeat the original commit.
The agent must echo the reviewed report digest and configured commit.
It may request one exact listed file. No extra tests, arguments, local
edits, endpoints, source roots or fixture overrides are accepted.

Revalidate the report on each call. Plan a different commit before
running it. Reconstruct the CLI invocation from the approval, including
the import root, async plugin setting, minimum collection, manifest
paths and exact data pins. Directory selections can include different
Python files at the candidate commit. The guest can read all inputs.
Do not approve confidential data. Require the expected revision, snapshot,
selection metadata, ordered file list and exit code. The selection ID
must match for the same snapshot and complete selection. A narrower
selection or changed snapshot requires a different ID.

Compare only repeated, complete collections with matching identities
and counts before reporting a transition to passing or failing. Changed
or missing evidence cannot contribute to a claimed improvement. A
single-file result carries the original report size and a partial flag
when other files were omitted. The status covers only the returned files.
Tests themselves may change or misreport their outcomes. This tool
neither proves a repair nor replaces the independent acceptance gate.

Run `make check-mcp check-python check-sandbox` with locked MCP dependencies
and the documented local images. Remove the startup arguments to roll back.
