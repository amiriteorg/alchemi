# ADR 0149 — Recheck moving public branches once

## Context

During a [batch](0125-contract-batch.md), a public branch can advance
while the worker tests other repositories. Withholding the earlier
review protects the agent but can leave a busy project without evidence
until the next scheduled job. Repeating the entire batch can create
another long delay.

## Decision

Add an optional `--recheck-moved` flag to the trusted batch worker.
Keep the default two owner listings and existing behavior when omitted.
When enabled, compare each complete static inventory with the confirmed
tip sampled after the checks. Only a different commit on the same
eligible public repository triggers another pass. A failing test on
a stable commit, an incomplete inventory, a changed identity or an
unavailable branch cannot trigger one.

Discard every moved project's first result. Start one fresh inventory
for the moved subset in a separate temporary home without a baseline.
Repeat anonymous owner discovery and the numeric ID checks. Require
the Git HEAD to match the newly observed commit before fetching it.
Use the original operator inputs. Reapply all existing contract,
workspace, selection, integration and challenge checks. Never move an
approval to a new commit or merge evidence from the two passes.

After this work, sample the owner and every project once more, including
projects that were stable earlier. Preserve earlier identity and access
failures. A failed final listing leaves all projects unavailable. Require
each published review to match its final tip and the normal freshness
window. A second move or an unsuccessful retry cannot restore the first
review, even if the branch returns to the original commit. A project
can still change after its last sample.

## Operations and rollback

Allow for up to four paginated owner listings and two sets of jobs per
project. Keep both passes under the same batch and delivery locks. The
worker publishes once using the existing summary, exit codes and
[project handoffs](0148-agent-delivery.md).

Only when the flag is set, write `metadata/rechecks.json` in the private
aggregate. Version 1 binds the plan digest and finish time to the summary.
Each item in `projects` records the repository, numeric ID, previous
commit and requested commit. The list can be empty. It records intended
rechecks, including attempts stopped before execution. Use the summary
and receipts to establish actual outcomes. Keep this file out of agent
directories. Omit the option for rollback. No data migration is needed.

## Verification

Run the ADR 0148 suites. Check a stable failure, multiple moves, an
identity replacement, lost access, a rewind, a failed inventory and
late changes to a sibling. Confirm the new contract through Docker,
the queue and both handoff paths. Verify that a Python integration
pinned to the first commit stays unavailable on its replacement.
