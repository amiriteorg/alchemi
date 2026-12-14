# ADR 0082 — Scheduled contracts for reviewed pull requests

## Decision

Allow an operator to add one positive PR number to a [scheduled
contract](0069-scheduled-contracts.md). Preserve the default job,
static worker and generated-page jobs. The PR can receive new commits
from an untrusted author. Treat enrollment as permission to test
future reviewed heads for that PR in disposable guests. Restrict
execution to a dedicated worker with no project credentials.

Use the current completed scan, a complete inventory for the pinned
repository and a unique request in its PR summary. Check the head,
target, merge base, review counts and both static bundles against the
[private PR brief](0080-pr-inbox.md). Derive paths from validated
operator inputs. Fetch the exact commit anonymously from the selected
public repository. Keep the existing contract, image, optional workspace
pins and repeated guest checks. Recheck the scan after execution.
This job cannot establish whether the PR is still open or predict the
behavior of a merge commit.

## Evidence

Use a separate private lock and file under the owner's test directory
at `pulls/tests/PROJECT/pr-NUMBER.json`. While running or incomplete,
publish the stage, PR number and a null head. On completion add
`pull`, `base` and `briefAt` from the static review to the v1 contract
record. The standalone reader compares the record with the latest
brief. The MCP server compares the two operator-selected files on
every call and withholds results from a different scope, scan or
warned PR export. Never substitute a branch record for a PR, even
at the same head. Static advice and local edits stay unverified.

## Verification and rollback

Run the ADR 0064 suites with the runtime images and
`ALCHEMI_RENDER_RUNTIME=1`. Exercise a failing control, the matching
contract, stale and incomplete scans, changed tips during execution,
same-head collisions, local and simulated SSH reads and the stdio
client. Stop the PR job to roll back, archive its private record and
remove its MCP test argument. Existing branch jobs need no migration.
