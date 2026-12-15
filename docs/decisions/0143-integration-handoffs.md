# ADR 0143 — Integration checks in private project handoffs

## Context

A test can pass with packaged inputs while the ordinary scheduled run
still fails. Project agents need the two observations alongside contract
failures and static findings. The private worker receipt for a
[commit-specific integration](0142-scheduled-integrations.md) includes
the complete plan and should stay on that host.

## Decision

Require a pinned batch plan with one or more integration entries and
the explicit `--py-integrations` flag. Each entry specifies an absolute
plan path, digest, immutable image and two booleans. Require a matching
batch flag for each extra capability used anywhere in the plan. Reject
unused flags and never apply them to other projects. Invoke the existing
worker with only the permissions for this entry. Its independent plan,
image, repository, ID, commit and input checks still apply.

Keep contracts, [ordinary selections](0130-batch-python-suites.md),
challenges and integrations independent. An integration can run without
a selection and can never serve as a challenge control. Withhold results
when the final project ID or tip changes. Preserve unaffected projects.
Record an unavailable job as unverified. Keep the original batch exit
codes. Incomplete evidence takes precedence with 2. A repeated failure
otherwise yields 1 for the batch or 3 for the queue and handoff reader.
Static blockers continue to affect the batch separately.

## Delivery

Revalidate private results and construct an allowlisted record under
`integrations/NAME.json`. Include the identity, scan and job timestamps,
plan digest, image ID, framework, helper mode, package count, snapshot,
test paths, expected counts and suite IDs, report and selection digests,
both trials and bounded failure categories and lines. Exclude the plan,
input paths and pins, missing input hints, commands, source and diagnostic
prose. Limit the record to 128 KiB and bind its exact bytes to the
summary. Mirror only that project's export into the private handoff.

Both readers check identity, commit, generation, digest, collection and
trial consistency, and recompute the verdict. MCP also checks the local
Git snapshot for all files. Withhold invalid results independently and
give locally defined advice. Preserve repeated observations on a changed
collection but never count the job as passing. Do not combine counts
across environments. A passing integration covers only the approved
tests and cannot verify fixes. Handoff files and transport must be
trusted. A digest cannot authenticate a replaced export. Keep the
operator plan and Docker socket off the agent.

## Verification and rollback

Run the 0135 and 0142 suites. Compare standalone queue, checkout handoff
and MCP responses. Exercise missing and excess permissions, repeated
failures, modified receipts, local snapshot mismatch, changed collection,
new commits and sibling isolation. Upgrade readers before enabling
integrations. Older readers can omit results or reject the new fields.
Restore the previous approved batch configuration and remove integration
flags to roll back. No scheduled service or project changes are required.
