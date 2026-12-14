# ADR 0075 — Repeat approved page checks on scanned revisions

## Purpose

Generated pages can break after template changes while the generator,
test cases and their expected answers stay fixed. Extend the trusted
[scheduled job](0069-scheduled-contracts.md) with a separate render mode.
The static worker has no socket or execution authority. No job edits
the target checkout, updates refs or calls a hosted review service.

## Selection

Use the [setup guide](../../README.md#schedule-generated-page-checks).
The v1 [render plan](0073-generated-pages.md) still works unchanged.
The optional `followFiles` field lists distinct paths already selected
in `files`, limited to html, css, js, mjs and svg. A different `--head`
requires a nonempty list. Read the Git trees of both full commit IDs.
Every selected input must be a regular blob in both trees. Require the
same blob ID for each selection outside the list. This includes every
Python source. Ignore unselected files and preserve the original plan
digest. This compares snapshots without assuming a shared history.

The operator approves how data may vary. A pinned generator can still
interpret a changing file as instructions. Review this boundary before
opting in and keep all project execution inside disposable guests.
The CLI checks only the chosen files, states and viewports.

## Scheduled evidence

The job copies the exact approved plan bytes into a private directory.
Pin the repository name, numeric ID, two local image IDs, plan digest
and local socket outside the candidate. Verify a recent completed
inventory and fetch the scanned commit and any separate approved base
anonymously. Refuse missing or stale revisions and incomplete inventories
for the project by default.

An operator may name one selected JS, MJS or HTML template with
`--template`. For an incomplete inventory, require the matching nightly
JSON, SARIF and digest bundle, exactly one unparsed file and exactly one
blocker, a syntax.parse finding against that path. An acquisition error
or another blocker cannot use this exception. Keep ordinary contract
jobs unchanged. Indicate the incomplete static review with
`staticIncomplete` in the job summary.

The renderer decides the outcome. Validate its exit code, tested commit,
images, plan digest, input count and repeated journey evidence before
publication. Recheck the inventory after the guests exit. Keep prose and
paths out of the scheduler's summary. Atomically replace the private
render file with a running marker, then the original report on a
conclusive run or an unverified marker on failure. Match the 64 KiB
[inbox limit](0074-render-inbox.md). Report hashes need independent
operator review before sharing. Neither the scheduler nor an agent
updates a trusted digest automatically.

## Operations

Use a separate per-project lock under `~/.local/share/alchemi-render`.
Invalid startup arguments, inaccessible directories or lock contention
can prevent a new marker. Monitor the job exit independently. Check
for active jobs before removing an abandoned lock. Stop the schedule
and archive its private report to roll back. Remove `followFiles` and
the extra flags before reverting to an older binary.

Run the ADR 0073 and 0064 suites with `ALCHEMI_RENDER_RUNTIME=1` and
the documented images. Verify a real page in two fresh browsers, a
wrong result after an allowed change and refusal on generator drift.
Test incomplete templates, changing inventory, mismatched evidence,
old results, locks and the separate agent view.
