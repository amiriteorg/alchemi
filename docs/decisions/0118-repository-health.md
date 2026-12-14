# ADR 0118 — Track repeated findings across reviewed commits

## Decision

Use the existing [Autopilot](0066-autopilot.md) summaries to answer
a narrow question. Which rules recur on newly reviewed commits, and
which counts changed when the same commit was scanned again?

The standalone Python exporter reads the most recent 24 retained scan
directories through the completed latest scan. The operator supplies
one repository name and numeric ID. Export only the matching project's
counts, revision IDs, timestamps and rule IDs. Keep source, paths,
credentials, unrelated repositories and report prose out of the export.
The exporter rechecks the status and pointer before returning. It never
updates the worker. A worker-wide incomplete status can still have a
complete record for one project.

## Agent boundary

Require a matching [default branch brief](0067-agent-inbox.md), history
and numeric ID at startup. The operator owns the files and parent
directories. Check regular files outside the checkout, a 1 MiB history
limit, ordered scans, totals, latest commit, comparison pins and counts,
brief time and the visible subset of tasks. Apply the two-hour brief
limit and one minute of clock tolerance. A changed or unavailable file
fails the call. A previous response is never reused. The files are
unsigned. Only export from a trusted account.

The tool reads reports only. It cannot establish the latest remote or
local revision, verify behavior, attribute authorship or prove a patch.
Identifiers remain untrusted. Rebuild advice from the local guidance
table. Clients supply only the window length.

## Counting

Window membership uses scan start time. A gap marks an unavailable or
inconsistent historical summary, including a different ID for the same
name. Reject an unusable latest scan. Count each head once using its
last inventory in the window. Keep comparisons only on the first
observation of a head when the immediately preceding usable scan
in the window has its base and no gap intervenes. A missing comparison
has a null new-finding count. Inventory differences alone never count
as introductions or fixes. A rule can be present at many revisions
without any new match. Sort by introduction count, current inventory
and affected commits. Show at most 12 rules.

Report changed counts on rescans separately. The same input count
cannot establish the same configuration, tool version or coverage.
The timeline describes retained scans, not every commit or release.

## Confirmed defects

An optional private JSON file of up to 512 KiB holds at most 1,000
independently reviewed defects. Use one stable opaque 64-character
lowercase hex key per defect. Use the reviewed commit where the
operator assessed the defect. Supply a matching rule ID only if a
reviewer linked an actual inventory finding to it. Otherwise use null.

```json
{
  "version": 1,
  "repository": "example/shop",
  "id": 123456,
  "defects": [{
    "key": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    "head": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    "escaped": true,
    "origin": "unknown",
    "rule": null
  }]
}
```

Set `escaped` when the defect reached users. Record `origin` as
`ai`, `human` or `unknown` from independent evidence. Each matched
label consumes a separate finding of that rule on the selected head.
Reject duplicate keys and excess matches. Exclude labels outside the
retained commits. The denominator for both fractions is confirmed
defects in scope. Escape rate counts those that reached users. Rule
coverage counts those matched to a finding. A flagged defect can still
escape. These are sample metrics. Neither estimates all missed bugs.
With zero eligible labels both fractions are null. Recurring AI modes
require the same rule on at least two distinct labeled AI commits.
Omit individual keys and defect records from the agent response.

## Verification and rollback

Run the 0067 checks and `node --test packages/alchemi-mcp/test/health.test.mjs`
after building MCP. Include gaps, reused names, stale files, repeated
commits, malformed counts and missing or contradictory labels. Remove
the health arguments and restart the server to roll back. The original
inbox and worker state are unchanged.
