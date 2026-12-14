# ADR 0104 — Rank the next actions for a coding agent

## Decision

A working agent needs a starting point even when the inventory contains
hundreds of findings. Add a read-only MCP tool alongside the
[agent inbox](0067-agent-inbox.md). Use the same startup options, report
readers, identity checks and fresh working comparison. Accept only the
optional focus of `all` (default) or `reviewed`. The latter omits working
actions and retains the snapshot ID, counts and warnings. Never expose
an additional path, ref, execution or publication option.

## Interpretation

Preserve the reviewed revision and PR identity. For a working task, base
is the reviewed commit and head is the working snapshot. For a reviewed
static task, base is the previous commit and head is the reviewed commit.
Original test locations refer to `originalCommit`. The proposed implementation
is still the reviewed commit. Fixture transitions describe only the approved
experiment. Keep the unmodified selection's failures in the queue.
Static advice, path matches and experimental recoveries cannot verify a patch.

Show at most five actions. Rank evidence refreshes first, then static
blockers, failed contracts, blocking journeys, original test failures
and newly failing fixture cases. Next consider changed or incomplete
evidence, repeated failures, recoveries and coverage gaps. Follow with
new static findings and other reviews. Within the inventory prioritize
security reviews and keep indirect coverage hints and routine kit findings
lower. Prefer larger case counts within a tier and preserve source order
for ties. This is a presentation choice. All underlying gates stay intact.

Group repeated test failures by file and category. Report the most
frequent available line and up to three matching input paths by count.
These are independent observations. Count omitted inputs separately from
omitted actions. Neither measures the total unreviewed work in the repo.
Use fixed local guidance. Never include report prose, raw messages,
test names or expected answers. Identifiers remain untrusted.

A stale or future-dated brief suppresses all scoped statuses and actions
except the refresh request. Unavailable optional evidence retains a
warning and leaves independent results visible. An invalid brief fails
closed. Do not cache a previous response.

## Verification and rollback

Run the 0067 suites and Python, sandbox, render and render MCP checks.
Exercise both scopes, changed inputs, stale and invalid files, independent
location counts, scheduling and bounded output through stdio. Existing
clients can keep calling `alchemi_inbox` unchanged. To roll back, remove
the new tool registration and instruction and rebuild the server.
