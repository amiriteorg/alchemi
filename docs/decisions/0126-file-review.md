# ADR 0126 — Connect file-level review with direct contract examples

## Decision

The default agent brief shows at most twelve tasks. Repeated findings in
one module can fall outside that selection. A static import graph can
also miss tests that run inside external harnesses. Extend the private
[batch](0125-contract-batch.md) and [queue](0124-agent-queue.md) with an
opt-in file view. No static finding, test verdict or patch status changes.

## Export contract

The host receives an explicit `--file-review` flag. Only export after a
completed contract for the same project and commit, a fresh static
inventory and the final identity check. Revalidate the CI bundle and
approved contract digest before extracting details. A version 1 file in
`files/NAME.json` contains project name, numeric ID, commit, digests of
the brief and receipt, sanitized finding locations with rule and priority,
and explicit example labels with module paths. Preserve repeated findings,
including multiple occurrences on one line. Count invalid paths without
exporting their names. Never export test arguments, answers, declarations,
snippets, report prose or commands.

The summary row adds `filesSha256` for the whole file including the final
newline. Hash the compact brief and receipt JSON without that newline.
Digests check consistency. They do not authenticate a copied directory.
Use only trusted operator exports. Pin the directory by resolving the
generation link once. Keep the summary, map and project exports private.
If sharing one project, copy only its entries from the summary and head
map, its brief, receipt and file details. Preserve the latter three files
byte for byte. The reader needs no contract, credentials or Docker access.

## Interpretation

Require `--queue --tests --directory` with `--file-review`. Check the
existing revision, age, status and identity rules first. Verify all
digests, counts, brief task locations and observed labels. Rebuild
suggestions locally. Group by exact path, rule and priority. A direct
match means the approved requirement and one-based case number identify
a named function example in the receipt. The target module may call
other code. The receipt retains up to twelve passing and twelve failing
labels. Input-preservation results, project commands, generated cases,
journeys and API steps do not count as additional direct examples.
An absent match says nothing about runtime coverage.

Prioritize files with failed examples, blockers, security reviews, then
empty handlers without a recognized test import. Follow with remaining
findings and finally test-import hints alone. Among hints, show those
with passing direct examples last. Within a tier prefer more failed
examples, more empty handlers, more findings and then lexical path order.
Return five files per project or every group with `--all-files`.
The direct example map also includes matched modules with no findings.
Report unsafe paths and omitted groups separately. Preserve the primary
failed contract action, even when a supplemental export is missing.

## Limits and rollback

Cap each export at 10,000 findings and 2 MiB. An unavailable requested
export makes the result incomplete, preserving independent evidence.
The batch and queue retain their existing exit conventions. Older
clients can read the original brief, receipt and head map. Omit both
new flags to roll back. Existing worker installations need no changes.

Run the ADR 0125 suites and targeted file review tests. Include a repeated
failure, a fresh pass, more than twelve issues, an invalid path, changed
bytes, a mismatched project, duplicate labels, omitted details and a direct
example alongside a static import hint.
