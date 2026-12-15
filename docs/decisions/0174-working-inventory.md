# ADR 0174 — Recheck an hourly finding after an edit

## Problem

The [inventory](0173-agent-inventory.md) reproduces the reviewed commit.
The inbox identifies new working findings. An agent editing an existing
issue needs current locations even if several similar issues share a file.

## Decision

Add `--working` to `alchemi inventory`. Keep the committed inventory
intact. Add a `working` object with its own snapshot ID, verdict, behavior,
locations and `removedFiles` listing missing paths with reviewed findings.
Use the reviewed commit's policy and static input selection for both scans.
Apply nightly semantics, including imports and build metadata. Check
the selected working files again before returning. Include eligible
untracked inputs. Reject ignored tracked inputs, unmerged files, empty
snapshots, incomplete analysis and input drift. Neither scan runs tests.

With this option the exit status describes the working inventory. Return
0 for zero findings, 1 for findings and 2 for an unavailable result.
Allow 10,000 rows per inventory and 2 MiB for the combined document.
Use a separate Git review to check for deleted tests, removed exports
and changes to behavior. This command cannot clear those gates.

## Agent access

Use `--working-inventory` with hourly setup to opt in to sharing local
working locations, including untracked paths. Probe both views and
require the inbox to agree on the working snapshot before returning
client settings. Existing `--inventory` settings remain commit-only.

An explicit `working: true` query keeps the same brief validation,
filters, page size and redactions. The page lists current locations.
Its comparison preserves the reviewed snapshot ID, verdict, total,
blockers and filtered count. Group matching rows by original file,
rule and priority before redaction. Count decreases and increases
separately. Exclude missing paths from decreases and count their
reviewed findings separately. An unchanged count can hide replacement
of one occurrence by another. Renames can look like removal and
addition. No individual finding is certified fixed.

The two inventories, including snapshot IDs and missing paths, are
part of the continuation digest. Recompute every page. Never return
a partial comparison or downgrade to a committed page on failure.
Keep the [reviewer feedback](0172-agent-review-feedback.md) and
hourly artifacts unchanged.

## Verification and rollback

Run the 0173 suites and the CLI rules test. Cover policy deletion,
duplicate counts, shifted lines, untracked and removed files, parse
errors, withheld paths and cursor expiry after a source-only edit.
To roll back, regenerate settings with `--inventory` before restoring
the earlier CLI and server.
