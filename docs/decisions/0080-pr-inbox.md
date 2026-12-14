# ADR 0080 — Project-specific PR inbox

## Decision

Publish a single private v1 JSON file for each completed [open PR
comparison](0079-autopilot-pulls.md). Keep the original brief for
existing consumers. Expose the additional relative path as `inbox` in
the request row. Generate it only from a successfully staged review
after the target and list rechecks. A failure to write the export
aborts publication of the scan. Use completed outputs only.

The fixed path `pulls/inbox/PROJECT/pr-NUMBER.json` allows the reader
to retrieve a bounded file through the operator's current scan link.
One read avoids mixing an owner index from one scan with a brief from
another. A trusted operator can export the file without disclosing
the owner summary or giving an agent access to the SSH account.
Never construct paths from branch names, PR titles or report contents.

## Contract

The extra `pull` object records the PR number, PR ID, repository ID,
draft flag, observed target commit and new blocker count. The existing
head and base identify the reviewed commit and merge base. A target
can differ from the merge base. Preserve the distinction between
inventory and comparison verdicts. Require static results and
`verifiedPatch: false`. These fields describe an observation. They
cannot prove that a PR remains open or that GitHub has the same tips.

The [reader](../../tools/alchemi-inbox) accepts a positive decimal
`--pr` and optional full lowercase `--target` commit ID. Apply the
[ordinary reader checks](0066-autopilot.md) for age, checkout and local
edits. A mismatched supplied target adds a warning and exit 2. A missing
or invalid file yields exit 1. Never search another PR or branch.
The file must come from a trusted report directory. Operators must
compare the current PR identity and tips independently of this reader.

The [MCP inbox](0067-agent-inbox.md) takes the same file or a successful
reader export through its existing operator setting. Reject PR exports
with warnings. Check counts against verdicts and regenerate task advice
from local code in both readers. Keep SSH and GitHub credentials outside
MCP. Agents cannot select a PR or fetch a report through tool arguments.
The local comparison still uses the reviewed head, including when a
later commit changes the checkout. Behavior remains unverified.

## Verification and rollback

Run the ADR 0067 and 0079 checks. Exercise local Git snapshots, simulated
SSH, invalid identities, stale exports, changed tips, mismatched targets,
missing reports, altered advice and the real MCP client. Test two worker
cycles. To roll back, use the original PR brief with the earlier reader
and MCP server. No existing report needs rewriting.
