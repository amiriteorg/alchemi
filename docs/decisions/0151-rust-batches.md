# ADR 0151 — Include Rust results in private Autopilot batches

## Decision

The worker can run one [scheduled Rust check](0116-scheduled-rust.md)
per participating project. Require both the `--rust-suites` flag and
a project `rust` object with an absolute report path, SHA-256 and immutable
image ID in the pinned batch plan. Reject unused opt-ins. Require a private
operator file and verify its bytes before and after the job.

The approved commit must equal the current static review. If it moved,
request a new approval without starting the Rust job. A branch recheck
uses the original pins. Reconstruct the approved snapshot from local Git
before starting the isolated attempts. Preserve the independent contract
and Python results even when a Rust job fails or remains unverified.

## Evidence

The worker checks the full receipt against the approved plan. Export only
the scope, timestamps, approval digest, exit code, outcome, snapshot ID,
minimum, build profile, attempts and optional guard observations. Keep
package and file names, input lists and fixture hashes out of the Rust
receipt. Bind its SHA-256 to the project entry. Use the same publication
checks for the aggregate, individual copies and recurring handoffs.

The offline queue checks the project ID, commit, receipt digest, time
ordering, counts and verdict. It trusts the worker's snapshot and private
harness comparisons. For MCP, the operator supplies the original report
and its digest separately. Rebuild the plan from local Git and validate
the receipt against it, including guard sites, before returning a scheduled
observation. Derive guidance locally. Never give the agent Docker access
through setup. A changed approval requires a new agent configuration.

Unverified evidence takes precedence and yields exit 2. A repeated failure
yields batch exit 1 and queue exit 3 when the rest is complete. An observed
early return keeps the Rust run unverified even if the harness reports all
passes. A passing run covers only the approved selection. No repair is
verified and no changes are made to project repositories.

## Compatibility, checks and rollback

Upgrade readers first. Existing batch plans work unchanged. A server with
both a handoff and a Rust approval now requires the scheduled receipt for
the inbox. The separate approval tool still works without a scheduled run.
Older readers may reject the additional metadata or omit Rust evidence.

Run the [Rust job](0116-scheduled-rust.md) and [agent setup](0144-agent-setup.md)
suites with the Rust image, Docker socket and `ALCHEMI_RUST_MCP=1`.
Cover early returns, failures, passes, moved branches, missing receipts,
changed counts, approval drift and setup without execution access.
For rollback remove the Rust fields and flag, review the new plan digest,
refresh the batch and regenerate agent settings without the Rust arguments.
