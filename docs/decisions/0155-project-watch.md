# ADR 0155 — Monitor approved public projects on a trusted host

## Decision

Run the [batch](0125-contract-batch.md) and [recurring agent delivery](0148-agent-delivery.md)
from a foreground Node process. The operator selects one public GitHub
owner and up to 20 named repositories with numeric IDs. Reuse existing
approvals, immutable images, private files and isolation checks. Never
pass the Docker socket to the static worker, Git checkout or agent.
The worker makes no GitHub writes and installs no services.

The watch command accepts `--interval-minutes` from 5 to 60 (default 10)
and an optional `--cycles` from 1 to 9999 before a mandatory `--`.
The remaining arguments are normal batch arguments with `--handoffs`
and `--agent-directory` required. Fail closed on extra or duplicate flags.
Run sequentially and sleep after completion. SIGINT or SIGTERM interrupts
sleep or asks the worker to finish its active poll. Allow the supervisor
enough time for the approved suites. Use service-level logging with the
same access restrictions as the watch directory.

## Freshness and failure

Every start does a full poll. Hold the batch lock across sleeps. Bind a
dedicated private root to the owner, names, IDs and agent directory.
Take the delivery lock during each poll. Revalidate the operator plan
before discovery and publication. On each poll list the public repositories
and check their IDs and eligibility before querying Git HEAD. A stable
poll costs one listing plus pagination. Active polls add the batch's
listings, including any [bounded recheck](0149-batch-recheck.md). Adjust
the interval to the API budget. A branch can advance after sampling.

Test new or changed heads, retry missing inventories, repair missing
delivery links and refresh projects at the first poll at least an hour
after the previous start. A failing assertion at a stable commit does
not cause repeated immediate execution. A successful discovery cannot
approve new inputs. Reject a missing or changed contract, workspace or
suite approval before scheduling that project. Recheck those files before
publication. Execution retains all existing worker checks.

Resample every selected project after active work. A lost identity,
unavailable head, changed approval or late move of an idle project
withdraws its usable evidence. The next eligible poll can recover.
Discovery outages produce incomplete results. Persistent identical
outages need no new generation until refresh. Use the existing two-hour
reader expiry. A long run can outlast the freshness window.

Keep only scheduling metadata between polls. Unchanged projects retain
their links, timestamps and verdicts. Never reload scheduling decisions
from disk or copy forward test results. Publish the changed subset to
a private batch under `updates`. Its latest link refers to that subset
only. A handoff is atomic per project. There is no cross-project transaction.

## Operator interface

Read the owner-only `status.json`, atomically replaced on each transition.
Version 1 uses kind `watch`, the pinned plan digest and a state of
`checking`, `complete` or `failed`. Each completed poll also prints one
JSON line with cycle number, start and finish times, refreshed count,
projects and overall exit code. Each project records its repository, ID,
sampled head or null, last generation time, batch folder, last trigger,
exit code and any incomplete reason. Never treat a poll timestamp as
proof that tests just ran. Consult the corresponding project handoff.

Exit codes use the highest severity across all projects, including idle
ones. Zero means no blocking result for the selected checks, one means
a blocker or failure, and two means incomplete evidence or operational
failure. The process continues across project failures. A finite or
gracefully stopped run returns the last completed poll's code. A malformed
configuration, lock conflict or publication error stops the worker.
A startup error can leave older status on disk. Check liveness separately.

## Operations

Start with two cycles and a separate output tree. Verify revisions and
results with the project inbox. Only expose each numeric directory to
its own agent. Keep all history private. Monitor storage, age and errors.
Retain referenced batches, current generations and generations needed by
in-flight readers. No automatic deletion is performed. After a crash,
verify the process has stopped before inspecting locks and partial output.
Restarting always regenerates results. To roll back, stop the worker and
use a one-shot batch with separate output and delivery roots. Repoint
clients and check freshness. No project migration is required.
