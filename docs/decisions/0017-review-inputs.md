# 0017 · Combine scanner findings with inline review comments

## Context

A generated change can pass project tests, carry scanner findings and
attract several review comments. Each provides different evidence. A
comment might ask a question or describe a fixed problem. A finding
may apply to an older checkout. Only a separate acceptance check can
confirm the intended behavior.

## Decision

Extend the existing [offline report imports](0002-external-diagnostics.md)
in scan and audit. Use local [SARIF exports](../../fixtures/reports/review.sarif)
and selected [GitHub line comments](../../fixtures/reports/reviews.json).
No credentials, requests to review services or new dependencies are needed.

The adapters decode typed fields with the existing Serde dependencies.
Treat the data as untrusted. Omit messages, snippets, suggestions, thread
bodies, diff hunks, author names and URLs. Include driver and rule identifiers,
relative filenames, numeric comment IDs, recognized bot labels, priorities
and locations. These fields can still be sensitive. A source label records
what the file says. It cannot authenticate the author, report or tool.

- Accept self-contained SARIF 2.1.0 runs with explicit results. Reject
  incomplete runs, invocation errors, suppressions, absent findings, external
  properties, custom URI bases and unsupported locations. Keep one finding
  per supplied physical location. Use explicit level, then rule default,
  then warning. Promote by rule security score when higher. A successful
  parse cannot establish full coverage or the scanner's revision.
- Require current right-side top-level line comments. Check commit ID, range
  and raw file bytes. Never parse prose into an executable check or a severity.
  A comment counts as a review item even when other sources flag its line.
  Thread status and completeness remain the operator's responsibility.
- The CLI checks a bounded, single-decoded local URI against its own file
  inventory before opening any target. Reject duplicate SARIF documents
  after JSON normalization, duplicate comment IDs and invalid line ranges.
  Use Git only for a trusted checkout. Compare regular blob identities
  from the HEAD tree with unfiltered working file hashes. This catches
  changed targets even when the index assumes a file is unchanged.
  Line-ending conversion or checkout filters can conservatively reject
  a review. All new inputs and targets are rechecked before output.
- Keep the executable snapshot separate. Review evidence has its own ID
  over ordered input bytes, Git head for comments and the names and bytes
  of all referenced files. The optional `--review-id`
  compares that ID on subsequent runs. Files absent from the location
  list remain outside this check. Two reads help detect edits during verification.
  This cannot prevent transient filesystem changes or prove a SARIF file was
  produced from these bytes. Regenerate scanner exports after every edit.

## Shared lines and consumers

Core groups zero-based issue indexes by exact relative file and start line.
A group includes at least one new import and at least two distinct source
labels. SARIF uses the driver name, GitHub uses the recognized provider or
one shared fallback label, and existing diagnostics use their tool prefix.
Compare labels case-insensitively. Keep all findings and priorities. Two
start lines that differ stay separate even if their ranges overlap.
Neither grouping nor the number of comments changes the audit verdict.

Expose this metadata in optional version-one audit field `reviewInputs`.
The [stdio server](0003-stdio-mcp.md) accepts absolute paths at startup.
It rechecks counts, blocker totals, groups and the configured input kinds.
A client cannot select a report through a tool call. Use a separate session
for comparisons, challenges, strengthening or repairs. A static export
cannot be rerun against an in-memory patch. Verify new exports after
applying a change.

## Verification and rollback

Run `cargo test --locked -p alchemi-cli --test imports --test scan --test audit`,
`make check-mcp` and `make check-audit`. Exercise the interactive HTML report
offline. Removing the optional input flags restores the existing contracts.
No persisted state or migration is involved.

## Extension

[ADR 0031](0031-review-suggestions.md) adds opt-in verification of one
inline suggestion and an offline HTML view for all repair modes.
The normal review import continues to ignore proposed replacements.
