# ADR 0212 — Recognize focused Jest tests

A green run can skip most of the suite when a developer leaves a focused
test behind. The [independent baseline](0211-independent-arena.md) exposed
22 missed labels. Extend the existing high-severity focused-test rule.
Keep the same rule ID, disable switch, fingerprint calculation and direct
`test.only`, `it.only` and `describe.only` checks, including custom fixtures.
A finding can block static review. It cannot prove a test ran or was skipped.

## Recognition

Read the existing syntax tree and collect declarations before resolving
calls. This handles later declarations and local shadows including parameters,
block bindings and function-scoped variables. A named or namespace import
from `@jest/globals` or a direct constant binding from its unshadowed
`require` can expose Jest names under aliases. Only infer unbound `fit`
and `fdescribe` globals on test paths recognized by the shared graph.
The original direct checks remain syntactic even for local fixtures.

Match literal bracket and dot access, concurrent tests and ordinary or
tagged `each` tables. Count the outer table invocation once. Keep references
to an uncalled table, dynamic keys and unrelated receivers out. Inspect at
most four properties after the root, enough for a namespace followed by
`test.concurrent.only.each`. No new package, module lookup or configuration
execution is involved. Do not infer arbitrary global aliases, dynamic
rebinding, wrapper exports or runtime reachability.

Resolving a name climbs from the call to the top of the file. Do that only
for a call whose name or last property can mean a focused test in some
scope and collect the declarations when the first such call needs them.

Update the fixed advice for agents and the standalone inbox. Recommend
removing focus, checking aliases and running the entire suite. Avoid
copying labels or test bodies into review text. Revert the detector,
advice and Arena references as a unit to restore the previous behavior.

## Verification

Run the [0211 checks](0211-independent-arena.md), adapter tests, CLI scan
and review tests, and `make check-ci check-github-review check-github-org`.
Check JSON and SARIF locations and fingerprints, disabled rules, typed
parameters, shadowed names, namespace calls, partial tables and the
committed PR verdict before and after removing focus.

The [same 39 snippets](../fixtures/arena/jest/cases.json) produced 25
matches and zero extra reports in each of five release runs. The previous
binary matched four. One configured `context.only()` alias still has no
binding in the source. Keep that miss in the report and preserve exit 1.

On the same Apple silicon Mac, alternating old and new binaries over
the Jest corpus gave median times of 236, 214, 181, 160 and 150 µs before
and 495, 304, 267, 244 and 236 µs after. Each run timed 21 passes after
warm-up. The [new reference](../arena-jest.json) is the middle run by
median, with a p95 of 289 µs. Recognizing more calls costs time on these
small examples. These timings do not predict whole-repository latency.

Large projects paid more. Resolving every call took 44% of a review of a
TypeScript monorepo with 9,462 source files. Skipping calls that cannot
match cut the median of three `alchemi gate` runs on one commit there from
20.3 to 12.1 seconds with the same decision. A generated repository of
3,000 small files showed no difference (411 and 413 ms). Both binaries
gave the same results on 36,000 random programs and on five folders of
that monorepo.
