# ADR 0061 — GitLab and Forgejo review jobs

## Context

Operators hosting repositories on GitLab or Forgejo need feedback in the
review discussion and on the proposed commit. The verification engine,
exit codes and artifacts already exist in [committed CI](0050-suggest-only-ci.md).
Keep credentials away from the reviewed checkout and sandbox.

## Decision

Run the [Node adapter](../../tools/forge-review.mjs) in a trusted, serialized
job with full local history and an Alchemi release binary built in a separate
trusted installation. Use Node 22 or newer and a trusted PATH. The adapter
passes only PATH to the CLI. It invokes `alchemi ci` with the exact target and
source commit IDs and `--merge-base`. The output directory must be new and
outside the checkout. The adapter checks the exit code, verdict, commit IDs,
runtime image when configured and SARIF run before using a result.

Local mode makes no forge request. It prints a bounded Markdown preview and
preserves the engine's exit code. Keep the three artifacts in private job
storage even on nonzero exits. Explicit `--publish` enables HTTPS requests
to a trusted installation URL. Subpaths and custom ports are supported.
Never use a URL from a webhook body, follow redirects, forward a token to
the CLI or execute a script from the source branch.

### Job inputs and authority

Use trusted CI metadata or an authenticated webhook receiver. The adapter
is a job command and does not accept or authenticate incoming HTTP requests.
The operator must validate events and select the installation, token, project,
bot ID, runtime and runner. Serialize jobs by forge, project and review
number. Trigger only on open, reopen or source updates. Ignore the bot's own
events. Skip note and status events. Keep fork reviews local. Reject a closed
review, mismatched project, Alchemi fix branch, changed branch name or stale
tip before publishing. Both branches must be available locally at the selected
commits. A GitLab merge request IID is local to the project.

Use a dedicated bot and inject `ALCHEMI_FORGE_TOKEN` at runtime. Pin its
numeric account ID independently with `--bot-id`. Protect the credentials,
Git configuration, job definition and all trusted paths from contributor
changes. Enforce least privilege and branch protection on the server.

- **GitLab** uses [REST authentication](https://docs.gitlab.com/api/rest/authentication/)
  with a project-scoped API token for the bot. Resolve the URL-encoded
  project path including any subgroups. Check the [merge request](https://docs.gitlab.com/api/merge_requests/)
  and [branch tips](https://docs.gitlab.com/api/branches/). Read and edit
  [merge request notes](https://docs.gitlab.com/api/notes/#merge-requests)
  and set a [commit pipeline status](https://docs.gitlab.com/api/commits/#set-commit-pipeline-status)
  on the source ref. Avoid duplicate pipelines on the same ref and commit.
  A conflict or missing permission fails the job.
- **Forgejo** uses the installation's [v1 API and token authentication](https://forgejo.org/docs/latest/user/api/usage/).
  The isolated Forgejo 17 test uses `read:user,write:issue,write:repository`
  for review. Restrict its repository access. Check the pull request and
  branch tips. Use issue comments and commit statuses. See the installation's
  `/swagger.v1.json` for the supported routes and status schema.

### Publication and failures

The summary includes commit IDs, counts, behavior status and at most ten
encoded paths, rule IDs and priorities. No source, raw evidence, test inputs,
review prose or response bodies are published. Static checks always identify
behavior as unverified. A status named `alchemi/review-N` succeeds only for
exit 0. Review, blocked and incomplete verdicts receive a failing status.
Retain the job exit as a gate. A missing bundle or an API error exits 2 and
can leave an earlier status unchanged.

Only the pinned bot's marked comment can be edited. Refuse ambiguous
ownership, a missing counter or a concurrent change. The default limit is
20 distinct summaries per review. Use `--max-reviews` from 1 through 100.
Deleting the marked comment resets the counter. This limits publications,
not read-only analysis. An identical delivery does not consume another
slot. Recheck the comment and tips before setting status. A retry can
finish a missing status without writing the same comment again. Confirm
the returned status, context, author, description and GitLab ref. Check
the original review once more after publication.

GitLab note scans are bounded to ten pages of up to 100. Forgejo 17's
issue comment list is unpaginated. An unexpected next page fails closed.
Status deduplication considers the latest matching GitLab status or the
latest 50 Forgejo statuses on the commit. If the context has fallen out
of that window a fresh status may be posted. Each response is limited
to 8 MiB and each request to 20 seconds within a 15 minute job deadline.
No atomic operation spans comments, statuses and branch changes. Concurrent
writes can leave stale feedback even if detected. Inspect the result, then
rerun with current inputs and a fresh output directory.

## Verification and rollback

`make check-forge-review` exercises both adapters with real CLI artifacts
and simulated API calls. It runs under `make check-ci`. With the pinned Node
image and socket, `make check-forge-runtime` also verifies that a behavioral
failure changes the status despite a clean static review.

For an isolated live test, set `ALCHEMI_FORGEJO_IMAGE` to the immutable
local image ID of the [Forgejo 17 rootless image](https://forgejo.org/docs/latest/admin/installation/docker/).
Run `make check-forgejo-live`. It starts a disposable container with networking
disabled. A test transport routes requests through curl on container loopback.
The temporary account and credentials stay inside. Only a synthetic Git bundle
and API responses cross the boundary. This checks real endpoints and response
shapes. It does not test TLS, reverse proxies, live GitLab or production permissions.

Set `ALCHEMI_PAUSED=true` to reject new jobs. Cancel in-flight jobs separately.
Remove `--publish` and revoke the token to return to local review. No database
changes, code writes, branch updates, merges or paid reviewer services are required.
