# 0026. Verify rejection of invalid input

Accepted

## Context

The [Node](../../fixtures/seats-node) and [Python](../../fixtures/seats-python)
booking projects reject negative seat counts and price valid orders. Both
accept zero seats. Their tests pass. A reviewer needs to distinguish an actual
rejection from returning a value, a broken import and a different exception.

## Decision

A version 1 function case supplies exactly one of `expect` or `expectError`.
An explicit `expect: null` still means a JSON null return. An error name must
be an exact string from the runtime's vocabulary. Node supports `RangeError`
and `TypeError`. Python supports `ValueError`, `TypeError`, `IndexError` and
`KeyError`. A conflicting expectation for the same module, export and arguments
is invalid. Explicit rejection cases support `preserveArgs`. They cannot set a
latency budget, scale a workload or seed an invariant. They consume one slot.

The [documented calls](0013-documented-examples.md) reader also accepts
`// => throws RangeError` or `# => raises ValueError` after a direct literal
call in the matching language. Invalid annotations leave the block unverified.
The parser never runs example code. A [promise](0025-readme-promises.md)
can contain both returning and rejecting calls in one block.

### Execution boundary

The CLI sends the same sandbox request for an ordinary and a rejecting
call. The expected result, expected class and contract stay on the host.
For a single invocation the runner records one JSON value or a separate
`raised` field and no values. A returned string such as "RangeError" cannot
satisfy a rejection. Only call and await failures can produce class evidence.
Import, lookup, argument binding before entering a Python function, output
conversion and runner failures cannot establish a rejection.

Match native Node errors by prototype and Python errors by exact type.
Other exceptions, including custom subclasses, share the label `other`.
No error names supplied by a project, messages, arguments or traces are
copied into rejection reports. These checks cover an externally observed
outcome. An unrelated bug inside the function could raise the same class.
Pair the invalid example with valid neighboring inputs and review the code.
As with other sandbox observations, the runner is not an attestation system
for adversarial code.

### Evidence and follow-ups

A rejection case has an `errorCheck` with `expected` and `observed`. The latter
is the observed class, `other`, `returned` or null when no observation exists.
A static preview has zero samples and stays unverified. A valid observation
requires one timed sample. Matching the class and every requested input
preservation check is required to pass. The MCP server checks runtime, class,
status, sample count and timing consistency before accepting the report.

- Repairs and challenges retain case identities. An unexpected return or
  different class counts as a mismatch. A broken import cannot witness a
  confirmed gap. Test generation records a class tag and, if requested, the
  inputs after the call. It requires the same inverted assertion controls
  and replay checks as [other regression tests](0014-regression-tests.md).
- Comparison repeats each supplied rejection twice in each snapshot. A
  conflicting reference blocks a match. Stable outcomes distinguish `same`,
  `accepted`, `errorClass` and input changes. Generated variations start from
  ordinary return examples only. Rejections never supply a JSON answer for
  exporting adjacent inputs.

Regenerate the CLI and MCP server together. Existing return cases retain
their JSON shapes. The Rust workspace's internal `Case<T>` distinguishes an
absent result from a supplied null. No persisted data or new dependencies
are required. To roll back, remove rejection cases and annotations and rerun
the previous version. Doing this removes those checks from coverage.
