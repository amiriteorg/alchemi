# 0008. Measure which changes project tests can detect

## Context

An import path indicates possible coverage. A passing test run establishes an exit
status. Neither tells a reviewer whether a plausible regression would fail a test.
For example, the [member pricing fixture](../../fixtures/challenge-discount) checks
three and twenty items. Both the project and its contract pass. Moving the discount
boundary by one item leaves the tests green and breaks an order of ten.

## Decision

Add an optional `challenge` command with a separate v1 result and an opt-in MCP
tool. Reuse the [audit](0005-repository-audit.md) evaluator, isolation settings,
snapshot identities and acceptance contracts. The existing `audit`, `repair` and
default MCP interfaces keep their contracts. No dependencies or data migrations
are needed. To roll back, remove `--enable-challenges` and stop invoking the command.

1. Collect two successful runs of the original project. Require a real root npm
   test command, any declared build and typecheck stages, valid parsed web sources
   and passing executable requirements. A failed or missing test, an unexecuted
   example or a parse failure prevents scoring. README drafts provide no oracle.
   Static review issues outside parsing are assessed separately by `audit`.
2. Visit binary operator tokens in JavaScript and TypeScript syntax trees. Include
   comparison boundaries, equality, boolean conjunction/disjunction and arithmetic
   pairs. Skip declarations with standard TypeScript declaration suffixes, test
   paths by convention and paths outside the repair path policy. Hidden files,
   unusual names and dynamic imports can reduce coverage. The import graph supplies
   related test paths for review. The complete project test command always runs.
3. Sample one site per file in path order, repeating rounds in source order. The
   CLI default is six sites, with an explicit range of one to sixteen. Git diff
   mode narrows eligible files only. Report the full eligible count separately.
4. Change one operator at a time in a copy of the snapshot. Repeat the checks in
   fresh offline containers. Verify checkout freshness after each evaluation.
   A failed prerequisite or unavailable execution ends that trial as inconclusive.
   Disagreement in the test result or failed example IDs is also inconclusive.
   A consistent nonzero test result counts as detection, even if a runtime error
   caused it. No assertion coverage is inferred from that exit.
5. A surviving mutation has two passing test commands. It might be equivalent.
   Only repeated measured JSON mismatches within any timing budget or visible
   browser assertion mismatches are witnesses to a missed output change. Timeouts,
   exceptions, budget failures and missing imports alone cannot establish one.
   A confirmed gap counts a surviving **change** with witnesses, once per site.
   The reported failure concerns the simulated change. The original implementation
   passed the example.

## Limits and consumers

The CLI emits text, JSON or a self-contained HTML report. Reports identify
locations by one-based line and UTF-8 byte column. The trial ID fingerprints
the operator position, source file path and contents, and replacement. Tests
can be strengthened while preserving trial identity. Each trial also records its
modified snapshot ID, both outcomes when available and related test paths.
Source, patch text, titles, arguments, expected values and raw test logs are omitted.

The optional MCP tool requires a matching server and CLI, a startup contract and
local image and socket. It accepts only the latest passing Node audit's snapshot,
samples up to three sites and checks the summary against the evidence. Never
authorize execution from a tool-supplied path, command or project configuration.
A full CLI sample can use up to 34 audit evaluations. Use a smaller limit or a
changed-file scope on slower projects.

Mutation testing cannot prove a specification complete, distinguish all equivalent
changes, validate arbitrary test commands or protect against tests designed to
recognize the experiment. Two runs catch some flakiness. Review surprising results,
particularly around nondeterminism, script failures and type coercion. No generated
change is written or offered as a repair.
