# ADR 0216 — Separate project quality checks at one commit

A clean change review can coexist with a pre-existing security finding.
An agent can also make its tests pass by coding the same misunderstanding
into the tests and the implementation. A project check needs the inventory
and an independent expectation, with enough detail to fix each problem.

## Decision

Add an opt-in `quality` command. The CLI resolves a local Git commit and
runs the existing static nightly review. Only the product profile with an
explicit external contract and pinned sandbox settings may additionally
run the existing repeated nightly evaluation at that same commit. Recheck
the requested reference before emitting a report. Retain the two reports
and their distinct snapshot IDs. Runtime selection excludes static-only
inputs such as Rust and build metadata. Never stage extra files to make
the IDs agree. Do not fetch, write state, read previous reports or run
project scripts on the host.

Core derives independent checks for source review, built-in web security,
requirements and collected tests. Only the first two are required in the
static profile. The product profile also requires the full runtime review,
including build checks. The exit code expresses policy, never a new
behavior verdict. A missing required check takes precedence over findings
for the exit code while all observations remain visible. Review findings
are leads for investigation. The security check covers only default web
syntax rules in selected files. Output is private and can contain paths,
rule guidance and requirement IDs.

## Alternatives and costs

Keeping separate commands is useful for focused reviews but leaves every
consumer to reconcile results. A weighted score could hide a failed check.
Importing separate JSON files would need authentication and replay. Fresh
evaluation costs a second source pass in product mode and avoids trusting
a candidate's own report. No new service, storage or dependency is needed.

## Verification and rollback

Run the CLI review integration tests (including the ignored quality test
with a pinned Node image), core tests, `make check-review check-mcp` and
the full engineering profile. Check missing coverage, committed input
selection, existing security findings, independent failed examples and
missing test collections. Existing review and CI schemas stay unchanged.
To roll back, resume separate inventory and review commands and revert
the new command. Consumers must reject unknown report versions.
