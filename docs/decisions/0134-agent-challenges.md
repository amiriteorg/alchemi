# 0134. Deliver selected Python test gaps in private handoffs

## Decision

An operator may request a [selected challenge](0133-selected-challenges.md)
in a [Python batch](0130-batch-python-suites.md). Require both
`--py-suites --py-challenges` and at least one project with a selection
and a `challenge` object. Reject unknown options, workspace jobs and
limits outside 1–6. Only the operator can choose an optional Python
file and line. The agent reader has no execution capability.

Check the passing contract and passing scheduled selection separately.
The original approved diagnostic report must be passing at the exact
reviewed commit. A newer branch tip needs separate operator review.
Use the same Git object acquisition as a scheduled selection. Run
`test-challenge` with that pinned report, contract, selection image and
operator socket. Bound the command to ten minutes and 128 KiB of output.
The CLI checks both approvals again and repeats all baseline observations.
The challenge guest image can differ from the independent contract image.

## Evidence

Retain the original suite and contract receipts. Bind the challenge to
the repository, ID, head, contract timestamp and selected receipt digest.
Check the approval digest, image, contract digest, snapshot, selection,
baseline counts and trial totals. The operator summary contains a status,
limit, selection ID and digest of the extra receipt. Paths and case
positions stay in private files. Export only after checking the project
identity and branch tip again. Keep each project's handoff separate.

The standalone reader checks the receipt and its links to the two
controls. It uses fixed guidance by operator category. A gap points to a
sampled implementation line and one-based positions in the expanded
contract. No source, expected answer, test output or generated patch is
needed. The controls and trial results stay separate in the queue.
Operators must protect the summary alongside the reports. File digests
detect mismatched copies and do not authenticate a replacement directory.

If any trial is unverified, the result is incomplete even when other
trials show gaps. Preserve those gaps. Missing or invalid challenge
evidence yields an incomplete result without discarding independent
failures. A moved commit with an otherwise usable selection gets a
specific warning. Exit 2 takes precedence for incomplete evidence.
Otherwise a gap yields 1 for the batch or 3 for the inbox. Test failures
and static blockers take priority over a missed assertion in agent advice.

## Verification and rollback

Run the ADR 0130 and 0133 suites and `make check-github-org`.
Check equal results from queue and handoff, a corrected test, an unchanged
answer, approval drift, failed controls and altered receipts. Deploy the
reader first. Older readers may omit challenge results or reject the new
exit status. Roll back by restoring the prior pinned plan and removing
`--py-challenges` from the host command. No migration or worker change.
