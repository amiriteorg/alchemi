# ADR 0173 — Reproduce the full inventory for an hourly agent

## Problem

The [brief](0066-autopilot.md) prioritizes new findings and samples
twelve tasks. An agent working on another file needs the remaining
locations, including repeated findings. Copying an organization's
full worker directory would also expose unrelated results.

## Decision

Use the trusted CLI's existing static nightly evaluation for
`alchemi inventory PATH --head COMMIT`. Require a full lowercase
local Git commit ID, check the resolved commit, load that commit's
policy, and omit all execution settings. Return compact version 1 JSON
with the reviewed head, snapshot ID, verdict, unverified behavior and
ordered rule, file, line and priority records. Preserve duplicates.
Emit no bundle, source, explanations, test commands or fixes. A complete
inventory exits 0 when empty and 1 with findings. Exit 2 without a
partial inventory for invalid input, incomplete analysis, more than
10,000 rows or more than 2 MiB of encoded output.

Opt in with `tools/alchemi-agent --autopilot --inventory`. Probe the
read-only tool before emitting client settings. Allow it only with an
[hourly branch or PR scope](0169-hourly-agent-setup.md). On every page,
validate origin, local history, freshness and scope, invoke the CLI with
only the reviewed head and trusted checkout, then check the brief again.
Require agreement on commit, exit status, verdict, total, blockers and
the reproduced inventory sample. Reconstruct the sampling order using
the brief's new tasks. Those tasks may include base-only removals.
The full inventory describes the proposed tree alone. Neither those
comparison tasks nor the entire original list are independently proved
by the brief. The CLI output is a fresh local measurement. Different
versions can disagree. A mismatch fails this tool without disabling
the original inbox.

## Paging and privacy

Each page returns up to twenty findings and fixed local advice.
Use one-based ordinals from the unfiltered CLI order. Match exact
file, rule and priority together. Report global totals, up to twelve
rule counts ordered by blockers then frequency, and a separate count
matching the filters. Count unsafe paths as unlocated and omit their
path and line. Keep paths and rule identifiers private and treat them
as untrusted. A connected agent may forward them to a model.

The continuation binds the offset, filters, repository, generation,
PR identity, local snapshot and every location. It detects drift and
accidental reuse. It grants no permissions and provides no producer
authentication. Each call recomputes the inventory and retains no
page cache. The [feedback file](0172-agent-review-feedback.md) still
covers only the original sample. It cannot change these results.

## Verification and rollback

Run the CLI review, setup and inventory tests, plus the 0067 suites.
Cover nightly parity, dirty files, invalid commits, incomplete analysis,
omitted locations, unsafe paths, duplicate occurrences, replaced PRs,
changed reports and continuation errors. Without the new flag, tool
availability and existing reports are unchanged. Remove the flag from
client settings before reverting the server and CLI together.
