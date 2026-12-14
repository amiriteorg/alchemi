# ADR 0066 — Scheduled GitHub reviews and agent briefs

## Context

An operator wants one installation per owner. A coding agent needs the
relevant findings for its checkout without GitHub write access. A single
unreadable project must not block comparisons for other repositories.

## Decision

Extend [the owner job](0064-github-organization.md) with an alternative
`--user LOGIN` selector. Anonymous discovery lists public repositories
owned by that login. Authenticated discovery lists the token owner's
repositories and checks each owner against the requested login. Organization
discovery and the existing limits still apply. The version 1 summary
includes exactly one of `org` and `user`.

The optional `--since` input supplies only owner-bound repository names,
numeric IDs and commit hashes. Always compute a fresh head inventory.
When both identity fields match and the commit differs, fetch the base
into the same temporary repository and run the CLI comparison. The base
rules govern both snapshots. The inventory and comparison can therefore
use different rules. Validate both bundles and require matching current
snapshot IDs. For explicitly configured runtime audits also match the
suite, current checks and outcomes. Keep comparison results in `changes/`
under each project report. The job exit is the worse of the inventory
and comparison exit codes. A missing pin is incomplete. An unchanged
commit saves a comparison and still gets its full review.

## Operation

[Autopilot](../../tools/autopilot) builds from a trusted Git archive using
digest-pinned Rust and Node images. These provide the existing CLI build
and job runtimes with Git. No additional application packages are required.
Use a regular Linux operator account with a local Docker Engine. Treat
Docker control as privileged. The container runs as the operator UID
with a read-only root, no capabilities, limited CPU, memory and processes,
and 2 GiB of temporary storage. It can reach GitHub. Its only persistent
writable mount is the private owner report directory. An optional read-only
token file is available inside the container. Restrict its permissions
and scope. Never mount a Docker socket or execute candidate code here.

Start on install and restart. Wait an hour after completion. Manual
requests during a scan are ignored. The worker atomically replaces
`status.json` and the `latest` link. A failed discovery can leave the
previous report in place. Monitor state and timestamps independently.
Allow for GitHub API limits, large repositories and interrupted scans.
Keep the newest 24 scan directories plus any older active baseline.
Provision a quota and monitor free space. Repeated aborts before a summary
can leave partial runs until the next completed inventory.

The `baseline` link selects a private `pins.json`. A successful inventory
can establish an initial pin independently for each repository. Keep an
old pin through failed downloads, parsing or comparisons. Never reinterpret
a replacement name or ID as a continuation. A missing repository in
automatic selection leaves the comparison incomplete. After confirming
an intentional scope change or an irrecoverable old commit, pause the
worker, archive the baseline symlink under a different name and resume.
This intentionally starts a new history for the entire owner. Uninstall
keeps reports. To roll back, reinstall from the previous trusted revision.

## Agent contract

Each private `agents/` folder holds lowercase Markdown and JSON filenames.
Include the review time, revisions, coverage, verdict and up to 12 items.
Prioritize blockers and then new issues within each priority. Use fixed
advice and a verification step. Omit source snippets, freeform review
messages and unsafe path strings. Treat all identifiers as untrusted.
`verifiedPatch` is always false. A suggestion grants no execution authority.

The [reader](../../tools/alchemi-inbox) reads one bounded file locally or
via a preconfigured SSH alias with strict host checking. SSH login can
confer broad access. For less trusted agents export only the relevant
brief to a local directory. Report timestamps over two hours old or more
than a minute in the future, incomplete reviews, dirty trees and mismatched
commits yield exit 2. Reading a brief does not confirm worker health or
that a remote branch has stayed at that commit. Check the worker status
and use local review on the actual proposed branch.

## Verification

Run the suites in ADR 0064. Exercise a public Linux install and check
the container identity, mounts, status, two scans, pin advancement, and
retrieval from a matching and a divergent checkout. Use synthetic
credentials and a simulated transport for private access tests.
