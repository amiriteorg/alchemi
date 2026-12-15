# ADR 0148 — Keep one private review path per project

## Context

The [project handoff](0129-project-handoffs.md) isolates the evidence
for one repository. A path inside a numbered batch stops updating.
Mounting the whole batch to follow its latest link would expose other
projects and private test patches. The [agent setup tool](0144-agent-setup.md)
already preserves the operator's path and binds the repository ID.
The worker can use that path to deliver fresh results.

## Publication

Accept an optional absolute `--agent-directory` with `--handoffs`. Use a
dedicated new or empty owner-only directory outside Git checkouts and
separate from the batch output. Require a trusted parent and filesystem
support for POSIX permissions, relative links and atomic rename. The
worker account is the only writer. A second lock in the delivery root
excludes other workers, including jobs with different batch directories.

Bind the root to the canonical batch directory, owner and sorted set of
numeric repository IDs and names. Bind each ID directory separately to
its project. Store only digests of these identities in private `.scope`
files. They catch configuration mistakes, not a malicious writer.
Reordered projects and revised operator plans can reuse the directories.
Use a new delivery root for a different scope. Approval changes may also
require new client arguments and a restart.

For each ID, stage a unique `review-UUID` directory. Write the same
validated records to separate regular files in the scoped destinations.
Never traverse a previous export or copy the aggregate tree. Keep the
version 1 handoff schema, checksums and status rules. No plan, sibling
rows, private patches or execution settings are added. Directories use
0700 and regular files use 0600. A project may see its prior reviews.
Expose only its numeric folder through read-only storage. Agents sharing
an unrestricted worker account are not isolated.

Check every destination before switching any link. Reject a changed
directory, an unexpected current target or an existing regular file at
`current`. Replace each relative `current` link by rename within that
folder after staging completes. A reader resolves the path once per
request. The previous generation remains available to in-flight readers.
A failed check or incomplete row is still a result. In particular, a
lost tip or changed head publishes metadata without a usable brief,
preventing fallback to a former pass. Normal validity and two-hour
freshness checks still apply.

## Operations and rollback

Publication is atomic per project. There is no cross-project transaction
or power-loss guarantee. The aggregate latest link is still detached at
the start of the batch and published last. During a scan, pause or
interruption, a project may still point to the last completed review.
After an I/O failure, different projects may have different generations.
Monitor the job exit, timestamps and aggregate summary. After interruption
first confirm that no job is running. Inspect the batch and delivery
locks and any partial generation before recovery. Never point an agent
at a staging directory. Rerun the job to resume publication.

Manage retention on the trusted host. Keep current and any generations
still used by readers. The worker does not delete history, update client
configuration, send messages or install a timer. To roll back, disconnect
the mounts or point clients to the original one-time handoffs, then omit
the extra option. Omitting it alone leaves the last published links.

## Verification

Run the 0129 and 0144 suites. Test mixed and unavailable results, root
collisions, project swaps, delivery interruption, private patch exclusion
and a real MCP connection that moves from failed to passing, loses access
to a tip and recovers without reconfiguration.
