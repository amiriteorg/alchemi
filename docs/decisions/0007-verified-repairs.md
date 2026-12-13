# 0007. Verify a repair against the failing acceptance contract

## Context

A proposed change can pass a project's tests while breaking a previously correct example.
Parcel Counter demonstrates this at the free shipping threshold. A change to $49 fixes
the $50 order and keeps both npm tests green. It also gives away shipping at $49.

## Decision

Add an optional `repair` command and a separately enabled MCP tool. Keep the existing
finding-based patch tool and the audit v1 contract unchanged. No persistent state or
new dependencies are required. Remove the MCP flag and stop invoking the command to
roll back. Use a matching CLI and MCP package.

1. Load a reviewed JSON contract and the same bounded source snapshot used by
   [audit](0005-repository-audit.md). Check any supplied snapshot ID before execution.
   Run the original project in the configured local image. Require a concrete failing
   case or journey and complete evidence for every example and declared check.
2. Consider only existing source files reachable from failed cases through the local
   import graph or loaded during failed [browser journeys](0006-browser-journeys.md).
   Test paths are excluded by naming convention. Hidden components, manifests,
   JSON, moves, additions, deletions and non-ASCII paths are unsupported.
   Path names in a diff only select entries in the in-memory snapshot.
3. Accept one exact unified diff or try at most six automatic proposals in source
   order, including pairs of script and CSS edits. The syntax adapter tries numeric
   comparison boundaries and live form properties. A CSS heuristic matches simple
   pixel widths against the measured viewport and overflow. No example answer is
   inserted into the source. These heuristics have limited coverage.
4. Rebuild a canonical diff with one context hunk per file and reapply it in memory
   to check byte equality. The submitted and reconstructed diffs each have a 64 KiB
   limit and at most four file targets. Distant edits can exceed the reconstructed
   size limit. Only the reconstructed diff is eligible for output.
5. Audit the entire modified snapshot. Require all examples and declared npm stages
   to pass, zero blockers, and no new findings. Compare the count for each rule,
   file, line and evidence tuple. Moving an existing warning can conservatively
   reject a repair. Repeat in fresh containers using the same snapshot and image.
   Both runs must retain the changed files in the scope of the original failures.
   Check the on-disk snapshot, contract and rule settings after each audit.
6. Only a successful confirmation can produce a `VerifiedRepair`. The CLI prints
   source only in explicit patch mode. The MCP client receives structured evidence
   only. The checkout stays unchanged.

## Evidence and limits

The v1 report records the baseline, outcomes by requirement and one-based example
index, project checks, blockers, attempts, resolved failures, regressions, added
issues and confirmation results. `submissionId` identifies the exact input or is
null for automatic repairs. `diffId` identifies the canonical patch. Both use SHA-256
over the eight-byte big-endian byte length followed by the UTF-8 bytes. These hashes
identify content. They provide no signature or provenance guarantee.

The MCP operator must explicitly enable repairs with a trusted contract, image and
local socket. A new accepted audit request invalidates the previous session snapshot.
The server sends the diff on stdin and checks the response against the submitted
bytes, latest failed snapshot, image, exit code and both sets of passing outcomes.

Keep independent requirements outside the project. Test file names, import graphs
and loaded assets are heuristics. Code can special-case examples, tamper with checks
inside its own process or exercise untested paths. Two executions can miss flaky
failures. Only declared budgets are enforced. Repair does not run host compiler
plugins or reuse imported diagnostics from a different snapshot. Review the patch,
add lasting regression tests and rerun relevant external checks before merging.

## Extension

[ADR 0031](0031-review-suggestions.md) adds opt-in verification of one
inline suggestion and an offline HTML view for all repair modes.
The normal review import continues to ignore proposed replacements.
