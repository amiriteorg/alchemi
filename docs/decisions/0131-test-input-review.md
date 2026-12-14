# 0131. Review pinned inputs before replaying a Python suite

## Problem

The [selected runner](0095-test-input-manifests.md) must refuse to
stage a changed data file, helper or tool. A generic refusal leaves an
operator with hundreds of pins to inspect. Regenerating all hashes would
silently authorize changes.

## Decision

Add a separate static comparison. Require a full local commit ID, an
absolute external regular file and the trusted SHA-256 of its exact bytes.
Use the input fields of an ordinary v1 Docker diagnostic report. Reject
duplicate JSON keys, probes, combined replays and empty pin sets. Rebuild
the approved source snapshot and check the test selection, import root
and all pins against the original Git commit. The CLI ignores trial
outcomes. It cannot certify the report or authorize a new run.

Compare only the approved paths at the requested commit. Read bounded
Git objects without a checkout, pathspec expansion or a sandbox. Use
the same input roles, script checks and file limits as the runner.

- A match requires identical bytes and a permitted mode. A shell source
  can have either regular mode. An image tool must remain executable.
- A missing path includes a rename away from that path. New paths are
  outside the comparison.
- A link, disallowed mode, invalid text or failed script check counts as
  invalid. Other byte differences count as changed.
- Exceeded read limits or unavailable objects stop the entire comparison.

The v1 report binds both commits and the report digest. Each of
`fixtures`, `shellSources` and `imageTools` counts `matched`, `changed`,
`missing` and `invalid`. Exit 0 for a match, 1 for differences or 2
without a report when comparison fails. Only an explicit CLI request
includes relative paths in sorted order. Never return file contents
or replacement hashes. Behavior remains unverified.

## Agent boundary

Use the operator's [report](0097-agent-test-results.md) and inbox at
startup. The read-only MCP tool accepts no arguments. Revalidate the
report and the repository brief on each call. Refuse incomplete or
warning-bearing briefs, those over two hours old or more than one
minute ahead. Validate exact identifiers, per-group totals, result
fields and exit code before returning counts. A socket is unnecessary.

## Rollback

Omit the command and revert the CLI and MCP additions together.
Existing reports, scheduled verdicts and execution policy are unchanged.
