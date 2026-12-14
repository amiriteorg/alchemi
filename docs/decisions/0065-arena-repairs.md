# 0065. Replay Arena repairs against additional examples

## Decision

Measure the existing [repair verifier](0007-verified-repairs.md) with
three embedded projects. Use the same checkout-independent approach as
[static Arena](0045-web-policies-arena.md). The shipping and queue projects
cover a boundary error in Node and unwanted input changes in Node and Python.
Include the project bytes, test suite, both contracts, expected failure,
case identity and negative control in the corpus fingerprint.

Only an explicit `arena run --repairs` with local image IDs and a socket
can start guests. Require passing project tests and the specified reproduced
failure on the original project. Run the existing generator against the
visible contract. Submit the exact verified diff to the same verifier with
three additional examples appended. Preserve the test suite identity and
require a distinct baseline snapshot for the expanded contract. Each proof
requires two passing candidate runs. No project checkout, external report,
model or published patch is involved.

A fix that waives shipping at $49 passes the original $50 example. The
control must reproduce that success and then fail the extra $49 example
with unchanged project checks. Stop without a score on incomplete baseline
evidence or control failure. Keep unsuccessful generation and replay in
the denominator. Public examples can be learned or specially targeted.
The benchmark provides regression coverage only.

## Verification

Run [the documented commands](../../README.md#benchmark-verified-repairs).
The hosted job uses digest-pinned images on a disposable runner. The local
runner selects the immutable image IDs. Compare these and the platform
when interpreting measurements. The commands require no forge credentials.

- Require the reviewed corpus fingerprints, exact ordered static observations
  and perfect aggregate and per-rule precision and recall on these fixtures.
  A duplicate consumes an extra observation.
- Require 21 timed passes per static suite. Allow 5 ms median and 20 ms p95
  to catch large regressions with room for shared runner variation.
- Require all three verified fixes and the rejected control. Allow six
  proposals and 120 seconds per case including generation and replay.
  Container startup affects this wall time. The control runs separately
  from the case budget and has no published latency.
- Test the grader with altered measurements and the [reference run](../arena.json).
  A fresh CI run never overwrites the reference. Review corpus and budget
  changes alongside new measurements before replacing it.

Revert this change as a unit to withdraw the new CLI flags, CI step and
static report. There is no stored project state to migrate.
