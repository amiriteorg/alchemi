# ADR 0050 — Suggest-only CI

## Context

A pull request may change tests, policies and build scripts together with the
implementation. Review needs a stable comparison point and a clear separation
between static findings and executed acceptance examples. Running a reviewer
from the proposed checkout would let that checkout control its own gate.

## Decision

`alchemi ci` shares the committed Git reader, impact graph, built-in policies,
sandbox contract handling and verdict logic of [local review](0038-local-git-review.md).
The operator selects a base and head or requests a nightly inventory. No
working-tree mode, candidate configuration, editor, model or forge client is
available to the command. Supported inputs follow the existing web and Python
review engine. A diff containing only unsupported files can have zero changed
inputs. That is a coverage limitation. An entirely unsupported snapshot pair
fails before the report.

Write a new directory outside the reviewed repository. The parent must exist
and be private to the operator. Each artifact is limited to 16 MiB. Consume
only after the process exits, retaining the exit code. Failed writes can
leave a partial directory. Always use a new path on retry.

- `review.json` is the version 1 committed review for a diff. Nightly adds
  `scope: "nightly"`. Both commit fields then name the requested head.
  Static analysis inventories all eligible files, so the changed list covers
  that inventory and previously existing findings are included. With an
  operator contract, the same committed tree is evaluated twice in isolation.
  Differing outcomes, checks or collected test identities are incomplete.
- `review.sarif` contains static issues with occurrence-sensitive fingerprints
  and encoded paths. A deleted export or test has base revision, path and
  line in properties and no head location. Run properties carry the verdict
  and behavior status. Never infer a pass from an empty results array.
- `digest.md` is a short human summary with up to ten findings. JSON retains
  the remaining findings, affected tests and any execution evidence.

The [GitHub Action](../../packages/alchemi-action/action.yml) is a thin,
opt-in adapter. It reads pinned GitHub event revisions, uses the job's
[workflow commands](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-commands)
for escaped annotations and writes a step summary. The Actions job supplies
the check and status. There is no separate Checks API write or dependency on
a reviewer service. Build the locked CLI from a trusted pinned action revision
outside the reviewed workspace or supply a trusted absolute binary. The
review process receives only PATH. Do not execute candidate workflow scripts
or candidate builds on the host. Any sandbox endpoint and external spec
must be selected by the operator.

Publication is off by default. On GitHub.com, a same-repository PR may opt
into a single [issue comment](https://docs.github.com/en/rest/issues/comments)
using the Actions bot token. Reuse the [summary adapter](0039-pull-request-feedback.md)
and validate both tips, the bot identity and the ownership marker. Re-read the
comment before writing. Serialize jobs per PR. A push or external write can
still race an API request. A stale response is an error. Re-run on fresh
commits. A changed summary updates the existing comment. An identical
summary within budget makes no write.

Only PR open, reopen and synchronize, schedule and manual events are
accepted. Fork PRs and nightly inventories never publish. A pause input,
recognized self-trigger or exceeded budget stops the Action with a failed
check. Bound job attempts to three and cap distinct published summaries in
the marked comment. The latter is a publication limit, not a durable quota
on read-only scans. Deleting the comment resets it. Job-level timeouts
provide the outer bound. Fix attempts, model tokens and spend are zero by
construction. There are no push, merge, issue-command or automatic fix paths.

## Verification and rollback

Use `make check-ci` for real CLI invocations against three temporary Git
repositories and an in-memory GitHub API. Cover duplicate deliveries, updates,
budget exhaustion, pause, stale commits, concurrent changes, fork events,
workflow escaping and invalid installations. Run `make check-review`,
`make check-github-review` and `make check-mcp` with the documented runtime
images. A simulated API does not establish a live installation's permissions.
Remove the optional workflow or disable publication to roll back. Existing
`review` flags, exit codes and the dedicated-user GitHub adapter remain available.
