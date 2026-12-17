# ADR 0209 — Bind challenge evidence to audited examples

Two matching observations can cite the same nonexistent example. The
ordinary MCP challenge reader previously checked the shape of a function
case label and whether the two runs agreed. Only the imported review path
checked every label against the audit. A report for a one-case contract
could cite a second case and claim a confirmed gap.

## Decision

Derive the allowed labels and their order from the last validated audit.
Mirror `Evidence::collect` in [the Rust collector](../../crates/alchemi-core/src/challenge.rs).
Within each requirement, record HTTP steps, function cases and journeys in
that order. Use the original requirement order. A case that checks its
arguments can report either an input change or an output failure on a
given run. These alternatives occupy the same position. An input change
always counts as a mismatch.

Validate every baseline and trial, including incomplete ones. Failed
examples must have strictly increasing positions. Mismatches must be an
ordered subset of failures. A test failure alone need not imply a wrong
answer. Different mutations can still expose the same gap.

Use the same map for ordinary and review-scoped challenges and for both
measurements in `alchemi_strengthen_tests`. A generated test can cover
several examples, but an example can be claimed only once in the set of
generated tests. Keep the existing eligibility, suite, repeated controls
and review target checks. Retain the separate outcome map for repairs.

The operator still trusts the local CLI and runtime. These checks detect
inconsistent evidence. They cannot establish that the supplied contract
is correct or that all behaviors were tested. No new fields, source,
arguments, test bodies or expected answers cross the MCP boundary.

## Verification and rollback

Run `make check-mcp check-challenge check-strengthen check-review-challenge
check-python`. Include the API, input preservation and Node suite SDK
fixtures. Exercise a non-existent second case, conflicting argument and
output labels, inconsistent ordering, incomplete observations and matching
but invalid before and after reports. Run the SDK tests after building the
server. Do not overwrite its JavaScript while a test is launching it.

A rollback needs only the earlier server build. It restores the weaker
validation. Recheck suspect results against the audited contract before
using them to guide a repair.
