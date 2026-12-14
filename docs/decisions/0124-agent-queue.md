# ADR 0124 — Rank projects against independently selected commits

## Decision

An operator outside a checkout can see a recent passing receipt for a
commit the default branch has already left behind. Extend the standalone
inbox with an explicit read-only queue. Retain the single-checkout reader
for working tree checks and the [MCP tool](0104-agent-next.md) for
detailed follow-up. Neither a static review nor a passing contract
establishes that a patch works.

Accept one owner and up to 20 named repositories. Read the static
brief and optional scheduled contract before looking up each public tip.
Use up to four workers. The GitHub option makes two anonymous HTTPS
requests per project to api.github.com, checking the full name and
public visibility and resolving HEAD by numeric repository ID.
Reject redirects, oversized responses and invalid commits. A rate
limit or failed lookup leaves that project unverified. For private or
offline use, accept independent operator pins instead. A pin file can
go stale. No mode promises that a branch stayed still after sampling.
Local exports and SSH accounts must come from a trusted operator.
The reader cannot authenticate the contents of a copied report.

## Evidence and ordering

Require a complete static default-branch brief with the same project and
commit. Its schema has no numeric ID. Completed contract receipts must
also match the selected repository ID. Require the scan, review finish
and contract finish in order within two hours, allowing up to a minute
of clock skew into the future. A missing or mismatched review withholds
all results for that project. A missing contract retains a valid review.
Only matching workspace diagnostics may supply changed and total counts.
Reject duplicate JSON keys, inconsistent task counts and repeated test
labels. Never pass through report suggestions. Rebuild them from fixed
local guidance, including in single-branch mode.

Rank current contract failures first, then blockers, refresh requests,
new findings, existing inventory and rows with no action. Break ties by
repository name. Keep one task from up to twelve reported candidates,
preferring blockers and new findings. Show at most twelve recognized
failure labels. Omitted labels never reduce failure counts. Include
warnings even when another action ranks higher. Incomplete evidence
takes precedence over failures in the exit status. The queue reads
only the scheduled contract when tests are requested. Other evidence
such as native test selections remains in the project inbox.

## Verification and rollback

Run the organization runtime, CI, review, GitHub review and MCP suites
from ADR 0067. Exercise both sources with synthetic reports and a
simulated GitHub transport. Check mixed failures, moved heads, stale
results, mismatched IDs, private repositories, workspace diagnostics
and locally rebuilt advice. To roll back, resume the individual reader
or reinstall its previous standalone copy. No worker changes are needed.
