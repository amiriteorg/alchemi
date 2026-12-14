# ADR 0074 — Share generated-page findings in the agent inbox

## Decision

An agent investigating a template can need both the raw source warning
and the behavior of the generated page. Extend the existing zero-argument
[agent inbox](0067-agent-inbox.md) with an optional, read-only view of
[render evidence](0073-generated-pages.md). Preserve the Autopilot brief,
working comparison and any scheduled results independently.

The operator selects a single report with the paired startup arguments
[`--inbox-render` and `--inbox-render-sha256`](../../README.md#share-generated-page-results).
Both require the existing project and brief configuration. Missing pairs
or malformed options exit 2. A render report identifies its Git commit,
plan and images but contains no repository name or timestamp. The operator
must approve the specific report for this repository. A digest establishes
byte identity only. It cannot authenticate the producer or prove recency.

## Evidence and privacy

Open one external regular file under the same 64 KiB limit as the brief.
Check the digest of the bytes being parsed on every call. Match the brief's
full commit, require both attempts and validate journey outcomes, issue
identities and priorities against the observations. Compare stable evidence
between visits. Keep both overflow measurements because a repeated layout
failure can vary in size. For an ID-only journey without selector metadata,
the report records an interrupted step through the interaction issue.
The original plan stays with the operator.

Return `rendered` with the reviewed commit, report, page and plan digests,
image IDs, input count, page size and ordered journey summaries. Show up to
12 findings per journey with blockers first and count omitted entries.
Use local guidance and group unfamiliar accessibility rules under
`axe.other`. Omit report prose, assertion targets and asset names.
The inbox cannot start a guest, publish a patch or mark local behavior
verified. Keep static warnings visible even after all journeys pass.

Return `render-unavailable` and omit the section for an invalid,
unavailable, unverified or mismatched report. Never reuse the previous
result. A stale brief retains its warning. There is no timer on this
separate historical report.

## Operation

Run `make check-render` and the suites from ADR 0067. Exercise both
outcomes, interrupted checks, changed files, corrupt reports and changed
pins through a real MCP client. Roll back by removing both flags before
switching to an older server. No data migration or new dependency is needed.
