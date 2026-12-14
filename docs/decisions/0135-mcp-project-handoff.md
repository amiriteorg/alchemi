# 0135. Read a project handoff in a coding agent

## Decision

Use `--inbox-handoff` with an absolute external project directory and
`--inbox-repo OWNER/NAME` to read a [scoped export](0129-project-handoffs.md)
in the stdio server. Do not mix it with individual inbox sources.
Use existing explicit flags for PRs and other job types. No handoff can
enable execution, choose the binary or supply a test approval.

Resolve one directory generation per request. Derive filenames from the
operator's project name. Use bounded, regular, external files with the
original compact encoding. Reject nested directory links. Require one
matching repository and ID in the heads and summary, one matching brief,
a consistent exit status and fresh generation time. The operator owns the
directory and delivery channel. Digests catch mixed files but cannot
authenticate an entire replacement directory.

The server uses the reviewed commit from the brief. The Rust CLI compares
it with the local checkout. As with individual inbox flags, the operator
chooses the repository and checkout. This does not discover a GitHub
remote, check the current branch tip or require a clean working tree.
Local changes can generate separate actions and never inherit scheduled
test evidence.

## Independent checks

Require matching digests, times, ID, commit and counts for the contract and
the [scheduled selection](0100-scheduled-selections.md). Keep the original
assertion controls and snapshot checks. The selection still requires a
separate operator test report and digest. Withhold unavailable results
and retain other verified inputs. When the batch reports changed test
inputs, compare their counts against a [local input review](0131-test-input-review.md)
at the exact commit. Name a discrepancy only if both agree. A file mode
change alone can produce a different count.

Check [challenge receipts](0134-agent-challenges.md) against the contract
timestamp and digest, exact selected receipt, original passing approval,
image, snapshot, selection, baseline counts, sample limit, unique mutation
IDs, ordered witness positions and attempt counts. The contract check and
the selected suite must both have passed. Treat a missing or inconsistent
challenge as unavailable. Never run the experiment on the agent's behalf.

`alchemi_inbox` can include `challenge` and `selectionDrift`.
`alchemi_next` ranks missed assertions after blockers and regressions,
ahead of generic static suggestions. Return at most five actions, with
operator categories mapped to local guidance and case positions counted
from one. Inconclusive trials do not establish gaps. Stale evidence does
not supply actions. Neither tool returns a patch or marks the working tree
verified.

## Compatibility and checks

The flag and fields are additive. Existing direct inbox arguments remain
supported. Restore them to roll back. Run the 0067, 0100 and 0134 suites,
including the MCP stdio tests. Check mismatched generations, altered
receipts, changed approvals, missing permissions, in-tree files, independent
failures, inconclusive outcomes and the five-action limit. Compare real
project handoffs with the standalone reader and approved selection reports.
