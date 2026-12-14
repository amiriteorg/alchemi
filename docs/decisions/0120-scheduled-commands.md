# 0120. Deliver command checks to the agent inbox

## Scope and trust

Use the [scheduled worker](0069-scheduled-contracts.md) to repeat one
[command plan](0119-command-tests.md) for a public repository or PR.
The static scan remains read-only. Only the test worker gets the private
examples, trusted image and socket. The schedule pins a repository name,
numeric ID, optional PR number and SHA-256 of the original unexecuted CLI
plan. Never compute the approval digest dynamically in the job.

The worker invalidates prior evidence under the project or PR lock before
reading the approval. Require a completed, recent scan and a matching
brief. A different head requires new approval before fetching any code.
Use the existing anonymous acquisition path for the approved head and
optionally one operator-selected historical commit. That additional commit
supplies explicitly selected modules. It is independent of the PR merge base.

Copy the bounded operator examples into a private temporary directory.
Rebuild the plan from the fetched Git objects without a Docker endpoint.
Compare every field, including the snapshot that binds the original
example bytes. Pass the approved snapshot into the CLI for execution.
Recheck the scan after testing and publish the private result by rename.
The console summary omits paths, IDs of individual cases and stream data.
Commands, Rust, Python selections and ordinary contracts use distinct files.

## Agent reads

Keep the plan and result outside the working tree. The agent checks the
pinned plan digest, repository ID, current brief, commit, timestamps and PR
identity including the target. Require exact ordered cases and module paths,
the CLI snapshot and image, legal attempt counts, mismatch fields, aggregate
status and exit code. Missing or inconsistent attempts leave the run
unverified even when another case failed twice. Preserve that failure for
investigation. Guidance comes from fixed messages selected by field and
outcome. Treat case identifiers as untrusted labels.

The reader can validate the result against the plan without storing the
examples or re-executing the program. It relies on the operator to protect
the worker, receipt and transfer. A digest alone cannot authenticate a run.
Use command-approval-required on head changes and command-unavailable for
invalid or missing evidence. Neither a passing run nor a static review
verifies a working change or proposed patch.

## Verification and rollback

Run the ADR 0067 suites and make check-command-tests. The PR fixture uses
two local Git commits and real offline guests. The stdio test exercises
rotation, changed approvals, mixed verdicts and malformed receipts.
Stop the scheduled command job and remove its four MCP arguments to roll
back. Existing jobs and inbox inputs require no migration.
