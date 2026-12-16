# ADR 0197 — Pin JSON Lines fixtures for selected Python tests

## Context

A test of a streamed response can fail on a missing recording even when
the recording is committed. A single JSON value cannot represent every
stream fixture. Tests may need blank lines, invalid records, mixed line
endings or a truncated last event.

## Decision

Extend the [operator manifest](0095-test-input-manifests.md) data suffixes
with lowercase `.jsonl`. Stage the exact UTF-8 text of a reviewed regular
Git blob. Parsing, decoding events and recognizing corruption belong to
the project tests. Require the existing digest, mode, size, path and
aggregate checks. The host never evaluates records. The guest treats
the file as data. Use synthetic transcripts since any staged content
is visible to untrusted tests.

The direct `--fixture` list stays unchanged. A missing input diagnostic
can identify a committed path. The operator must supply an explicit pin
for staging, including a separate pin for a fixture probe. The CLI,
guest and MCP reader use the same suffix. An agent reading a report
cannot add inputs or enable a rerun.

## Compatibility and rollback

Manifest version 1, report fields, selection digests and exit codes
stay unchanged. Existing pins still work. Older readers can reject
reports with the added suffix. Update readers before enabling those
pins and remove them before reverting. Regenerate affected approvals
against the desired runner and keep earlier failures in the record.

## Verification

Run the ADR 0098 suites. The live `jsonl_requires_manifest_pins_and_preserves_committed_bytes`
test checks an absent fixture, a pinned stream with mixed endings, a
changed working copy and a mismatched pin. Confirm that the collection
stays fixed, the selection changes and no record text reaches the report.
The selected MCP tests cover the manifest boundary and diagnostic paths.
