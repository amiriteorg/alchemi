# ADR 0228 — Onboard agents and check proposed commits

A recurring [App brief](0227-github-app-inboxes.md) represents a past scan.
It can guide a task but cannot prove a later branch is ready for review.

## Decision

Add an operator-installed [agent command](../agent-flow.md). Identify the
project from a single GitHub origin and the target from an explicit branch
or origin's symbolic HEAD. Preview by default. Write a deterministic
instruction block near the start of AGENTS.md, preserving existing content.
Keep hook and workflow creation separate opt-ins. Never replace another
workflow, configured hooks path or custom hook. Check conflicts before
writing. Publication of multiple files is not transactional. Inspect the
diff and rerun after an interruption.

The operator owns the tool, Git configuration, PATH and inbox routes.
Require a trusted checkout without concurrent writers during installation.
Reject symlink parents and final links. Use a private temporary directory
to replace existing instructions. Commit no machine-specific paths.
Only the local hook contains absolute executable paths.

Use the existing reader for optional branch guidance, bound to the origin
and current commit. Fall back to the compiled inventory if the reader
cannot supply a current result. Use fixed local guidance and preserve
the static behavior verdict. Never feed an inbox into the pre-PR decision.
Run [committed CI](0050-suggest-only-ci.md) for the current HEAD and local
target in a fresh directory. Check both JSON and SARIF pins and the exit
code. Reject dirty trees, ambiguous history, moving revisions, no supported
changed inputs and incomplete reports. Policy applies to new findings.
No network lookup, project commands, runtime approvals or remote writes.
The caller refreshes the target. Local hooks cannot enforce remote policy.

## Verification and rollback

Run `make check-agent-flow`, `make check-ci` and the full verification
profile. Exercise idempotence, link and hook collisions, real committed
reviews, stale inboxes, a moving target, unsupported changes and a push
whose SHA differs from HEAD. Keep the existing Action and reader defaults.
Remove the optional hook and generated files as described in the guide.
