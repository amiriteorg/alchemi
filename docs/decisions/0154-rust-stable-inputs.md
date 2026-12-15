# ADR 0154 — Rerun Rust tests when their inputs stay unchanged

## Decision

A documentation change can move a branch without changing any input
supplied to a Rust test. Support an explicit exception to the commit
rule in [ADR 0116](0116-scheduled-rust.md), [ADR 0151](0151-rust-batches.md)
and [ADR 0153](0153-scheduled-rust-comparisons.md). Keep the original
plan and digest fixed. Never carry earlier observations forward.

Only the trusted default branch worker accepts `--rust-follow-inputs`
with a single or paired CLI plan. A batch also requires `rust.followInputs`
set to true in each participating project. Keep the existing image
and comparison flags. Reject unused opt-ins, PR jobs and completed reports.

## Proof

Fetch both full commits from the same repository. The CLI's plan-only
`--follow-head` compares the complete maps of relative paths and bytes
before instrumentation. Standalone builds receive one Rust file. Cargo
builds include visible Rust sources, build scripts, WGSL, manifests,
the root lockfile and approved fixtures. Fixture modes and digests must
validate in both trees. Other file modes are absent from guest inputs.
The comparison covers only these inputs. It makes no claim about the
ancestry of the two commits or the rest of the repository.

Validate the original snapshot ID for each image, then issue new plans
bound to the new commit. The worker checks that only commit and snapshot
IDs changed. Start a separate execution with those new pins. Refuse any
change in the staged map before granting socket access. A rejected plan
requires approval. Unavailable fetches or malformed evidence leave the
job unverified. Keep contract results independent.

## Evidence and rollback

Recheck the scan and approval at publication. On a followed run bind the
original approval digest and `approvedHead` to the reviewed head, fresh
snapshot IDs and results. Keep input names and image IDs out of batch
receipts. The offline queue checks the two commit references and trusts
the worker for selection equality. MCP reconstructs each plan locally
from both commits and checks the receipt. An agent missing either commit
cannot validate the result. Manual tools stay scoped to the original plan.

Upgrade readers first. To roll back, remove `followInputs` and the worker
flag, pin the revised batch digest, approve the current commit and rerun.
No stored plan or repository needs migration.
