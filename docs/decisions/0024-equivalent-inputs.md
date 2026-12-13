# 0024. Check reviewer-declared invariants on equivalent inputs

Accepted

## Context

The [Node](../../fixtures/distinct-node) and [Python](../../fixtures/distinct-python)
examples count runs of equal values. Both pass the original project tests.
Moving the second occurrence away from the first reveals the error. A reviewer
knows the count should stay the same but may have no trusted implementation
to use for a differential comparison.

## Decision

A version 1 requirement can include an optional `invariants` array. Each rule
selects a one-based explicit function case within that requirement. The
reviewer supplies the original expected answer. The CLI applies a finite
metamorphic test by reusing that answer for every equivalent input. A
constant or otherwise wrong result on the original still fails. The runner
receives ordinary calls without the rule, expected answer or other results.

Each item supplies a `case` and exactly one `rule`. Argument positions start
at one. A `swap` requires two distinct increasing positions. An array rule
selects one argument. Both argument lists and selected arrays are limited
to 16 entries. Numeric literals anywhere in the seed arguments and result
must be exact integers in the range ±9,007,199,254,740,991. Scaling has its
own generator. Scaled examples cannot serve as seeds.

- `permutations` traverses source positions in ascending order at each depth,
  taking only the first available instance of each equal value. Skip the
  identity. Stop with an error on the first order beyond the remaining budget.
- `reverse` reverses the chosen array. `duplicateEach` repeats the first
  member of each contiguous run beside itself, one run per new case.
- A rule must produce a different input. Reject overlap between generated
  variations for the same module and export within one requirement.
  Independent literal, decision table, checklist and documentation calls
  may cover the same input. Reject disagreements about the expected answer
  for a seed or variation across the merged contract.

Append the calls after decision tables and before checklist additions.
Retain input preservation, the time budget and the ordinary 16 KiB limit
per case. All calls share the existing 32 execution slots with API steps,
browser journeys and scaling runs. No sampling or partial expansion occurs.
The original rules and derived calls enter the audit snapshot.

## Evidence and compatibility

Audit JSON and MCP optionally include `invariants` on each requirement.
Each group gives the seed case, rule, one-based `firstCase`, equality
`pattern` and source position `orders`. A pattern like `[1,1,3]` means
the first two entries are equal. Order `[1,3,2]` takes the first, third
and second entries. Swaps describe the whole argument list. Other rules
describe the selected array. Reported positions reveal lengths and equality.
Mismatch text for seeds and variations omits numeric answers. The transport
checks group boundaries, recomputes orders and checks that target, input
preservation and timing policy agree with the seed. It cannot verify
the original values from the position trace alone.

MCP retains the outcomes for repair checks. Challenges use ordinary case
numbers and repeated mismatches. Test generation retains both assertion
controls. Comparison exports remove generated calls in reverse order before
serializing the original rules so a subsequent load generates them once.
Checklist cases become explicit during export and retain their own checks.

Older contracts keep their previous snapshot encoding. For an older client,
`audit --expand-cases` (also available as `--expand-tables`) writes a private
version 1 contract with all tables and invariants converted to literal cases.
That loses provenance and restores ordinary numeric mismatch messages.
Re-audit the new contract before using its snapshot. Removing the rules
also removes their checks. No dependencies or persistent data change.

Run `make check-invariants` with the local Node and Python images, socket
and locked MCP dependencies. See [development](../../README.md#development).
