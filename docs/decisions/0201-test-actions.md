# ADR 0201 — Independent test actions

## Context

A generated-helper run selects one test file. The previous 16-report
limit forced operators to split larger selections across independent
configurations. A passing subset could hide an unobserved file or a
failure in a different subset.

## Decision

Extend [operator evidence](0141-operator-evidence.md) to 64 pinned
reports for up to 64 distinct files. Retain the 64 KiB path budget,
1 MiB per report and 16 MiB total. Charge each open file's size before
allocating its buffer. Keep Python comparisons at 16 and Cargo checks
at one. The existing compact reports, approval rules and setup formats
remain valid. Older servers require at most 16 reports.

Expose `alchemi_test_actions` only with independent test pins. On every
call revalidate all digests, the disjoint selection, its committed Git
snapshot and any hourly scope as for `alchemi_test_evidence`. Reject
the full request on any mismatch. The tool has no execution privileges
and cannot certify a fix. A scheduled verdict remains independent.

Reuse the operator ranking from `alchemi_next` without any scheduled
comparison. Prioritize missing or unstable observations, then repeated
failures, then missing coverage. Sort larger counts first within a tier.
Include a report digest for each action. Only trusted local guidance
reaches the client. A file can have several actions, so count cases
from the selection totals only. These totals exclude incomplete and
unstable observations and remain identical on every page.

Return up to five actions. Bind each continuation to the tool version,
selection summary, ordered digests including passes, ranked queue and
page offset. A cursor only selects a page within an already authorized
selection. Restart from the beginning after changing pins.

## Verification

Run the [setup suites](0179-agent-report-setup.md) and `make check-mcp`.
Exercise a real setup with 64 reports, a late incomplete file, a passing
selection, oversized inputs, scoped rotation, changed pins and expired
cursors. Check that the detailed tool and compact pages agree.
