# ADR 0232 — One decision per commit for work built in parts

A workflow can give parts of one change to several agents, integrate them and
continue with the next step. A review answers what is new since a base. It
does not say who has to act, and a second review of the same line looks like
a second problem. The workflow needs a pass or a fail and one task per finding.

## Decision

Add `alchemi gate`. It shares the comparison of `alchemi review`, so a
pipeline and CI can't disagree about a finding. It adds identity, owners and
a verdict. The review report does not change.

**Input.** Two commits, and the head must descend from the base. Rules come
from the base only. Every part, the integration and every step of a chain use
the same base, so no part can loosen a rule for the others.

**Identity.** A site covers the rule, the file, the evidence and the shape of
the code. It holds no line and no literal, following
[ADR 0231](0231-finding-identity.md). Some rules put a hash of source text in
their evidence. Leave it out of the site and the report. Read the site at the
commit that introduced the finding. The ID also covers the owner, since two
parts can add equal code, and a number, since one part can add it twice. A
later decision that follows an earlier one keeps the ID, even if the code
moves, and never gives it to another finding.

**Owners.** The operator lists commits with `--origin OWNER=COMMIT`. Each has
to lie between the base and the head. For each listed commit and the head,
ask only the nearest listed ancestors whether they had the finding. So a step
that brings back a repaired defect answers for it, and a finding of the base
stays there even after several small edits. If two branches add the same
finding, the first listed one owns it. Everything else belongs to `--owner`.

**Earlier steps.** `--since` is an origin that already passed. Its findings
do not decide again. Those that moved or changed are listed.

**Verdict.** Any open task fails. Otherwise a changed file that parses on
neither side breaks the gate, because nobody can say what the edit did.
Files that no rule reads are named in `coverage` and in the reason, but do
not fail, or a part that only writes documentation could never pass. The
exit codes match `alchemi review`.

**Rule digest.** A build script hashes the analyzer sources and the lockfile.
Together with the base's rules it identifies what a rule meant. It is the
same on every platform, unlike a hash of the binary, so a part checked in a
Linux guest and an integration checked on a Mac agree.

## Limits

Each listed commit is linked and compared separately, so the time grows with
their number. The base is [read once](0235-read-the-base-once.md) for all of
them. At most 127 can be listed. A finding across parts, such as an
import that lost its module, belongs to the integration.

An ID can change when no earlier decision is passed along. That takes a
function that is renamed and moved in one step, or the repair of the first of
two equal findings. An accepted finding then comes back as a task. It is never
the other way around.

## Verification and rollback

Run `cargo test --locked -p alchemi-cli --test gate`, the CLI `change::` unit
tests, the ADR 0231 suites, `cargo test --locked -p alchemi-core gate`, the
graph `nearest` test and the full profile. The command is new and stores
nothing. Remove it to roll back.
