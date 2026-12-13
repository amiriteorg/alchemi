# 0022. Verify that function calls preserve caller data

Accepted

## Context

The [Node](../../fixtures/queue-node) and [Python](../../fixtures/queue-python)
queue examples return the first ticket in alphabetical order. Both implementations
sort the caller's list in place. The project tests and an acceptance example
checking only the result both pass. Some APIs intentionally change their inputs,
so the caller must explicitly request preservation.

## Decision

A version 1 function case can opt into `preserveArgs`. The CLI requires an array
or object among at most 16 arguments. False and omission serialize identically.
Enabling the option changes the project snapshot. Existing cases, Markdown
examples and decision tables keep their previous behavior.

Each runner compares a fresh set of arguments with the original after the call
resolves and the timer stops. Node uses deep strict equality. Python checks
container contents and types recursively, so replacing 1 with true is visible.
The runner returns one sorted list of changed positions per call. This keeps
large workloads inside the container. Expected answers stay in the CLI.
Copying and comparing consume the existing sandbox time and memory limits.

The CLI checks row counts, ordering and position validity. Missing evidence
cannot establish preservation. `inputCheck` summarizes the original samples.
A scaling pass also checks warmups and each measured call. Any change fails
the workload, records `mutatedSizes` and prevents a speed comparison.
An invalid reference or a disagreement between paired comparison runs
withholds new examples. A repeatable candidate mutation takes precedence
over any simultaneous return value change. A replay case retains the rule.

A challenge can report a missed input change only when the project tests pass
twice and the same case violates the rule twice. For unscaled cases the
regression recorder pairs the result with post-call arguments. The CLI checks
both against the example before accepting a digest. The generated test must
pass both [assertion controls](0014-regression-tests.md). Generated source and
exported examples still contain input values. Keep them private.

In response to a measured change, syntax adapters can suggest copying a
JavaScript array before a consumed sort or reversal, or rebinding a Python
name to a sorted copy. Proposals are heuristic and can affect behavior outside
the supplied examples. [Repair verification](0007-verified-repairs.md) still
requires a reproduced failure, two green candidate runs, preserved original
tests and no new findings. MCP retains the case and input outcomes across
verification and checks the requested policy on comparison trials.

## Limits and rollback

The check covers observed post-call values. It cannot prove purity, identity,
absence of temporary writes, background changes or trustworthy behavior from
a hostile process. Runner instrumentation shares a process with the function.
Use a separate example for any untested size or input. Remove `preserveArgs`
and regenerate reports to use an older binary. Use `make check-inputs` to
exercise both runtimes and the SDK with the local sandbox.
