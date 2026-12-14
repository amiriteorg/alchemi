# ADR 0103 — Compare selected tests with additional data

## Decision

A missing input can make a correct implementation fail. Equal failure
counts can also hide a new failure replacing an old one. Add an explicit
experiment to [committed selections](0095-test-input-manifests.md).
Require `--head`, `--input-manifest` and `--diagnose`. Repeat
`--probe-fixture PATH=SHA256` for one group of 1 to 32 reviewed data
files. Reject duplicate or overlapping paths, non-data files, paths
over 512 bytes, invalid pins and more than 512 total pins. Keep the
existing file mode and size checks. Never expand a manifest from guest
diagnostics. Use separate runs for original tests and fixture comparisons.

## Execution

Run the expanded selection first to check all pins before executing code.
Run the baseline selection independently. Each uses two fresh guests per
test file. Keep the same commit, source paths, shell sources, interpreter
settings, collection minimum and immutable image. Bind the mode into
both guest requests and selection IDs. Bind the combined selection ID
to both selections. Ordinary runs omit these fields and use existing IDs.

During the comparison the guest returns sorted positions of failed and
skipped identities within the ordered test collection. The host checks
bounds, counts, uniqueness, disjointness and at most 4096 combined
positions per file. Never serialize positions or test names in reports.
Repeated attempts must agree on positions as well as digests, counts
and diagnostic assignments. Require the same collection digest, size,
minimum, skipped positions and consistency between failure digests and
position sets across groups. Withhold the transition counts for an
incomparable file. A matching skip set allows comparison of executed
cases but still prevents a verified run.

Report additional pins, expanded selection ID, per-file observations and
aligned transition counts in `fixtureProbe`. Preserve the original
manifest observations under `tests`. If either selection is unverified
or any comparison is unavailable, the gate is unverified. Otherwise
either failure fails the gate. A recovery suggests an input dependency.
It cannot prove correctness or entitle an agent to apply a patch.

## Agent use

Pin the compact report outside the checkout. The scheduled job and
local rechecks reconstruct the same experiment from the approval.
Enforce the existing size limits. Check scope, per-file trial consistency,
transition arithmetic, skip counts and aggregate verdict. The reader
relies on the trusted CLI for private case correspondence. Project tests
can misreport outcomes inside their interpreter. Review proposed inputs
independently and never infer that a fixture is safe from its suffix.

Run the 0102 suites and both Python frameworks. Exercise a recovery,
an introduced failure, exchanged failures, collection and skip changes,
invalid slots and malformed approvals. Roll back by omitting the probe
options and refreshing approved reports and scheduled results.
