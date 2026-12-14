# ADR 0062 — Verified repair branches on GitLab and Forgejo

## Context

Operators using [self-hosted reviews](0061-self-hosted-forge-reviews.md)
need a way to deliver a proven repair without altering the contributor's
branch. The forge file APIs differ in their treatment of existing branches,
modes, and branch names. Git can create a reference with an explicit
precondition that it did not exist. Keep that operation separate from the
review job and from the offline CLI.

## Decision

Use the [same proof and attempt controls as GitHub](0060-verified-fix-delivery.md).
The [trusted job](../../tools/forge-fix.mjs) defaults to a local patch.
Only explicit `branch-commit` and `stacked-pr` modes enable the network.
Keep the entire installation outside the checkout, including the shared
`fix-proof.mjs` and `forge-api.mjs` modules. Upgrade the tools and CLI together.

### Proof and transport

The additive `alchemi fix --format git-pack` uses the existing version 1
publication JSON and requires a native suite. On success, `publication`
also contains `commit` (SHA-1) and `packHex` (a hex-encoded Git pack up to
8 MiB before encoding). This private output contains source. Never log,
persist or accept it from another job. The operator adapter consumes it
directly from the child process, which receives only PATH. The CLI has no
network or forge token requirement. JSON, patch, publication and exit codes
retain their existing contracts.

1. Reconstruct the parent in a private, empty Git database. Capture the
   original tree object IDs. Replace only verified blobs, preserving modes.
   Write a single unsigned commit on the exact head with the verified tree
   and an Alchemi-Fix trailer containing the diff ID. Pack only the newly
   written objects. Original blobs and history stay out of the pack.
2. Check both branch names and tips, review state, repository and bot
   identity. Reject forks, marked commits and Alchemi source branches.
   Check again after proof. Use the trusted installation URL and original
   project path for both REST and [Git smart HTTP](https://git-scm.com/docs/gitprotocol-http).
   No redirects or checkout remotes. Require SHA-1, advertised source and
   target tips, a vacant fix branch and report-status.
3. Issue exactly one [Git create command](https://git-scm.com/docs/gitprotocol-pack)
   with an all-zero previous ID for `refs/heads/alchemi/fix-<number>-<head>`.
   A collision during the push fails even if the update would fast-forward.
   Require successful unpack and confirmation for this exact reference.
   Read the fix tip back through the forge and recheck the original review.
4. In stacked mode only, create a [GitLab merge request](https://docs.gitlab.com/api/merge_requests/#create-a-merge-request)
   or Forgejo pull request targeting the original source branch. Check the
   project, state, number, branches and commit, then check the tips again.
   Return only the mode, branch, commit ID, diff ID and trusted project URL.
   A human decides whether to merge. No automatic ref update or cleanup.

### Operator boundaries and rollback

Use one persistent absolute state directory per installation. Serialize jobs
by repository and review. Existing selectors and records are unchanged.
`--repo` also accepts nested GitLab paths. `--org` refers to the first path
component. Paths are case folded for state keys. Pauses and the three-slot
budget apply across revisions. Check the pause state before every request.
Set `ALCHEMI_PAUSED=true` to stop new adapter invocations. Each response is
limited to 8 MiB, each request to 20 seconds, proof to 15 minutes and new
requests to a 30 minute job window. Enforce an external job deadline too.

Inject `ALCHEMI_FIX_TOKEN` only in the trusted job. Pin the numeric bot ID
separately. Use a dedicated short-lived [GitLab project token](https://docs.gitlab.com/user/project/settings/project_access_tokens/)
with API and Git write access or a repository-restricted Forgejo token
with read:user, write:repository and write:issue for stacked reviews.
The Forgejo 17 test uses those scopes. Protect existing branches, deny
bypass and isolate workflows triggered by new branches from credentials.
The fixed commit identity is Alchemi with address alchemi@example.invalid.
Servers requiring a verified email or signed pushes may refuse the operation.

No transaction spans review reads, branch creation and PR creation.
Concurrent changes, ambiguous responses or missing fields can leave a branch
or review after an exit 2. Inspect the remote before retrying. To roll back,
pause delivery, cancel running jobs, remove the job and revoke access.
Keep reservation records. Existing review jobs work independently.

## Verification

Run `make check-ci` for controlled CLI replies and real local Git receive-pack
with simulated forge APIs. Run `make check-forge-fix` with the Node sandbox
and socket for actual repair proof. Add the immutable rootless Forgejo 17
image and run `make check-forgejo-fix-live` to push on container loopback
and check the resulting PR, parent and complete tree. This leaves live
GitLab, production permissions, TLS and reverse proxies unverified.
