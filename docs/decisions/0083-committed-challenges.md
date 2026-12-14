# ADR 0083 — Test strength at a reviewed commit

## Decision

Add an opt-in committed mode to [challenge](0008-test-challenges.md).
The operator selects a local commit and an absolute external JSON
contract. Load source files through the [Git review](0038-local-git-review.md)
reader, including only ordinary runtime inputs. Use the same default
policy as committed runtime reviews. Ignore working sources, project
configuration, ignore rules and the repository's own acceptance file.
Reject checklist, document and external review flags in this mode.

A second revision limits sampling to head files whose contents differ
from the supplied base. The caller chooses the base explicitly. Never
execute the base. An optional one-based source line selects only eligible
operators on that line. Honor both restrictions together. Reject a
missing or out-of-scope target. Keep the original incomplete verdict
when no eligible site is available. The limit applies after selection.

A pinned [workspace plan](0072-nightly-workspaces.md) can supply the
same extra inputs to root npm commands on every attempt. Keep the
image and plan fixed across mutations. Keep additional workspace files
out of source selection and independent acceptance calls. Check the
contract digest against the parsed bytes. Recheck external inputs and
named revisions before execution, after each evaluation and at the end.
Changes invalidate the result. Never write into the project or install
dependencies during a challenge.

## Evidence and compatibility

Committed v1 JSON adds a single `committed` object with `headCommit`,
`contractSha256` and optional `baseCommit`, `workspaceSha256` and
`target` (file and line). Omit reference names and operator paths.
Keep the same in-memory mutation IDs so a test-only commit can be
compared at the same implementation site. The snapshot ID describes
execution inputs. The commit and selection describe the sample.

Keep the existing exit codes and proof requirements. A surviving change
can have equivalent behavior. Require a reproducible mismatch for a
confirmed gap. A failed test command alone cannot identify the assertion
that caught a change. Ordinary working-tree challenges, test generation,
repair, MCP and CI retain their prior interfaces.

## Verification and rollback

Run the CLI challenge tests and the suites listed in AGENTS.md. Cover
a dirty checkout, changed pins, rejected targets, committed test changes,
working-tree compatibility and the live price threshold control.
Remove the new flags and return to the working-tree workflow to roll back.
