# ADR 0226 — Review a GitHub App installation on a trusted host

The existing organization checker consumes a token supplied by an operator.
A recurring private review should work without a personal token, an external
credential broker or a publicly reachable webhook handler.

## Decision

Add an optional [one-shot GitHub.com App runner](../github-app.md). The host
keeps the RSA key, signs an [App JWT](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-a-json-web-token-jwt-for-a-github-app)
and checks the installation, suspension state and owner before requesting
[installation access](https://docs.github.com/en/rest/apps/apps#create-an-installation-access-token-for-an-app).
The offline registration link grants nothing. Setup requests metadata alone
and creates a draft [required list](0225-required-coverage.md) after revocation.
The operator independently verifies this file. Never use live discovery to
reduce the denominator of a scan.

Request read-only contents for those numeric IDs and PR read access only
when requested. Reject unexpected permissions, expired tokens and incomplete
[installation inventories](https://docs.github.com/en/rest/apps/installations#list-repositories-accessible-to-the-app-installation).
The token spans the selected IDs, so PR read permission applies to the whole
batch. Split scopes for stricter isolation. Resolve a requested PR repository
by both reviewed name and ID. Reuse the static snapshot path. Only Git fetch
receives credentials among child commands. Never execute repository code.

Preserve the checker bundle and triage v1 formats under separate directories.
Use the owner's login as the organization field for both account types.
The new private v1 completion record contains coverage, the default inventory
exit code, optional PR evidence and the worst exit code across the checks.
Keep behavior unverified. Default branch movement or a changed installation
inventory invalidates delivery. PR tip drift invalidates that project's PR
evidence. These are point-in-time observations. Polling can miss intermediate
changes and does not provide an atomic snapshot across projects.

Attempt revocation in a finally block. Require confirmation before completing
a run. A crash or lost response can leave a token live until expiry. The
consumer must ignore directories without a completion record. No repository
writes, new library dependencies, listener, job installation or migration of
existing commands.

## Verification and rollback

Run `make check-github-org check-github-org-runtime check-github-review check-ci check-review check-mcp`
and the full profile. The App cases use local keys, simulated GitHub responses,
Git commits and the compiled reviewer. Check token permissions, scope changes,
credential isolation, fresh output, branch movement, PR handoffs and failed
revocation. Verify a real private installation separately before deployment.
Stop the new job, uninstall the app and revoke its key to roll back. Existing
checker and triage consumers can still read the default-branch bundle.
