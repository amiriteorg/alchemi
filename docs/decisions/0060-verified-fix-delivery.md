# ADR 0060 — Deliver a verified repair on a separate GitHub branch

## Context

The [repair engine](0007-verified-repairs.md) proves a patch against a
working snapshot. A pull request job needs to identify a specific committed
failure and publish exactly what passed. The [CI action](0050-suggest-only-ci.md)
retains its existing permissions and behavior. Publication has its own entry
point, explicit modes and separate credentials.

## Decision

### Local proof

`alchemi fix` takes a full lowercase commit ID, an outcome key from a
committed comparison, and the same trusted external JSON contract and
isolated runner options as review. Read blobs directly from Git. Never run
checkout filters, apply a patch on disk, read candidate rule overrides or
execute the candidate on the host. Require unchanged contract semantics
after each audit. Use the existing repair candidates or a supplied diff.
The selected outcome must actually fail. The complete candidate and an
independent confirmation must pass the repair checks with stable input
identity and test coverage. Verify that applying the canonical patch in
memory reproduces the confirmed snapshot. Reject recognized test paths.

- Default JSON version 1 includes `head` and the existing repair `report`.
  It contains no diff. Patch mode emits only the verified diff, with
  empty stdout on failure.
- Publication mode adds `publication` only after proof. Require a native
  Node, unittest or pytest suite with stable test identities and no skips.
  This output includes complete replacement file content. Keep it private.
- Exit 0 means verified, 1 means rejected and 2 means incomplete or invalid.
  Invocation errors can have no JSON. Local search defaults to three
  attempts, selectable from one to three. Existing `repair` keeps its own
  search limit, formats, omission checks and working-tree freshness checks.

For GitHub publication, reconstruct the full SHA-1 tree from the commit's
recursive listing in an empty temporary bare Git database. Assert the
unmodified tree matches the parent tree. Hash each new blob without
filters and preserve the original modes. Derive the expected tree ID
independently of the forge. Reject unsupported trees and inconsistent
listings. Tree identity covers all tracked files. Runtime verification
covers the declared contract and selected source files only.

### Delivery

Run `tools/github-fix.mjs` from an operator-controlled installation with
a trusted PATH, Git configuration, Node 22+ and locked release binary.
Keep the checkout, contract, token, state directory and host tools under
operator control. Never source the adapter, flags or workflow from a PR.
The child receives PATH alone. Never save a publication bundle in CI logs
or accept proof supplied by another process or artifact.

The default mode prints a local patch without credentials or network.
For `branch-commit` and `stacked-pr`, require a same-repository open PR
on GitHub.com and both expected commits. Refuse Alchemi branches and
marked commits. Reject forks. Check the original PR before proof and
again before creating a tree, branch and stacked PR. Only after proof
may the adapter transfer the changed files to that same repository.

1. [Create a tree](https://docs.github.com/en/rest/git/trees#create-a-tree)
   using the PR head tree as the base. Require the exact computed tree ID.
2. [Create a commit](https://docs.github.com/en/rest/git/commits#create-a-commit)
   with the PR head as its only parent. Check the returned tree, parent and message.
3. [Create a reference](https://docs.github.com/en/rest/git/refs#create-a-reference)
   under `refs/heads/alchemi/fix-<PR>-<head>`. A collision stops the job.
4. Only in stacked mode, [open a PR](https://docs.github.com/en/rest/pulls/pulls#create-a-pull-request)
   targeting the original PR branch. Check both tips and the new reference
   again. Return the URL and identifiers without the file contents.

The adapter cannot update an existing ref, force-push, merge, or edit the
original PR. Use a short-lived repository-scoped token with Contents write,
Pull requests read and, for stacked PRs, Pull requests write. Enforce
branch protections and restrict the identity's writes to the fix namespace.
Never grant it bypass permission. A human reviews and merges through the
usual gates. The reviewed project's own CI may run when a branch is created.
Isolate those workflows from privileged credentials.

### Operating limits and rollback

Use one persistent absolute operator directory across jobs. Serialize jobs
per PR. The publisher reserves one of three slots by default, or up to three
via `--max-attempts`, with exclusive file creation keyed by the lowercase
repository slug and PR number. Every reserved slot counts, including
unsuccessful runs, partially filled reservations and crashes. Keep the
records across pushes. Model usage and spend are zero. The proof subprocess
has a 15 minute deadline. No additional GitHub requests start after the
30 minute job window. Bound the operator job externally as well.

`alchemi autopilot status|pause|resume --state DIR` applies to this
publisher only. With no selector it controls the whole directory.
Use `--org OWNER`, `--repo OWNER/REPO` or `--repo OWNER/REPO --pr N`.
Scopes inherit wider pauses. Status reports the effective pauses and,
at PR scope, reserved attempts. Resume removes only a recognized marker
at the selected scope. The publisher checks the directory and pauses
before each request and before reserving attempts. In-flight work may
finish. Pausing cannot recall an already issued request.

A concurrent change or network failure can leave unreachable objects, a
published branch or a PR. Inspect GitHub before retrying. No automatic
cleanup or overwrite is attempted. To roll back, pause delivery, remove
the privileged job and revoke its token. Existing CI and local preview
continue to work. Removing the operator directory resets the budget.

### Verification

Run `make check-fix` with the pinned Node image and local socket. CLI
tests use controlled replies to exercise failed and incomplete confirmation.
The adapter tests run the release CLI with real Docker guests against a
temporary Git repository and simulate GitHub. They check exact blobs,
modes, unrelated files, pause scopes, budget, collisions and stale tips.
They cannot establish a live installation's permissions. Also run
`make check-repair check-suggestions check-ci check-review check-github-review check-mcp`.
