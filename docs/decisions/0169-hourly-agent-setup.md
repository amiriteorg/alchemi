# ADR 0169 — Connect a coding agent to one hourly review

## Context

The [hourly worker](0066-autopilot.md) publishes a default branch brief
and optional [PR reviews](0080-pr-inbox.md). These files are available
before a team has any approved runtime contracts. Existing
[setup](0144-agent-setup.md) supports local changes or a private batch
handoff. Connecting a static report previously required manual server
arguments and could follow an unintended PR if the file was replaced.

## Decision

Add an optional `--autopilot` mode to the offline setup command. Derive
one project from a single local GitHub origin, ignoring Git includes,
global configuration, credential helpers and lazy fetching. Select one
lowercase project path below the worker's latest directory or an explicit
absolute directory. Never enumerate repositories, query a forge, read
tokens, install a worker or ask for test approvals.

Require the original, bounded, pretty-printed JSON from the worker.
Reject stale, future, incomplete, mis-scoped and in-tree reports. Check
the inventory and comparison counts. Run the real stdio client and
compare the two tools' project, time, revisions, pull identity and finding
counts with the input. Read the report, origin and HEAD again before
emitting the private configuration. Preserve the external path so that
the next scan can replace the generation.

The new server setting `--inbox-scope` permits only a static inbox,
repository and root. Branch scope cannot read a PR. PR scope binds the
number, PR ID and repository ID. A supplied target also binds its commit.
Each inbox or next request rechecks the scope, local origin and ancestry.
Allow work on top of the reviewed commit and keep the working changes
separate. Missing local history fails closed. Tasks still use fixed local
advice. Emit explicit character ranges in shared JSON Schema patterns
because the MCP transport does not carry regular expression flags.

## Limits

Trust the operator, report directories and Git checkout configuration.
A branch brief binds a name and a Git history. It has no numeric
repository ID. Neither form proves producer identity, current worker
health, live remote tips or execution. Incomplete reviews need a new
scan. Restore the selected history locally after a shallow clone or a
rebase. An absent PR file must never select another review.

## Verification and rollback

Exercise setup against real project briefs and generated PRs. Rotate
reports, change both IDs and targets, add dirty and committed changes,
and test stale, malformed, missing and unrelated snapshots. Run the
0067 suites and check JSON and Codex output. Remove the generated entry
to disconnect. Existing manual configurations and test handoffs retain
their previous behavior. No report migration or permission change is
needed.
