# ADR 0180 — Equal snapshots in web tests

## Problem

A save test may accept unchanged bytes or a valid update. If both reads
fail in the same way, the equality branch can accept two missing or
malformed documents without ever checking that a save was possible.

```js
if (before === after) return true
const old = JSON.parse(before)
const saved = JSON.parse(after)
return saved.version === old.version + 1
```

## Decision

Use the existing web review parse and test file selection. Report
`testing.unchecked-snapshot` on a direct equality comparison of two
distinct identifiers if the other path immediately parses both with
`JSON.parse`. Recognize a return, a simple assignment with an explicit
alternative, a conditional expression or a logical OR. Treat true and
the strings old, same, unchanged and valid as possible acceptance.
Look at the first one or two statements, including a leading try block.
Follow simple initializers and call arguments with bounded depth. Skip
callback bodies and conditional reads.

Suppress the advisory for nearby direct parses of both values or a
paired guard such as `if (!valid(a) || !valid(b)) return false`. Look
back at most eight siblings in the same block, allowing comments and
simple string or boolean initializers for unrelated locals. A helper's
name cannot establish what it checks. The reviewer cannot infer schemas,
resolve aliases or shadowed globals, or account for arbitrary control
flow and validation elsewhere. Equality may be intentional.

Use a digest of the rule, enclosing context and sorted operand names to
compare occurrences across edits. Keep identifiers, values and source
out of the message. Give both agent readers the same fixed advice.

## Scope and verification

This review item can change exit 0 to exit 1. It adds no blocker,
execution permission or verified patch. Static behavior remains
unverified. The scan format and approval inputs are unchanged. Revert
the rule and advice together and refresh inventories to roll back.

Run the adapter tests, review, audit, CI, GitHub review, organization
and MCP checks listed in AGENTS.md. Cover moved comparisons, unrelated
reads and guards. In a separate Node contract, remove the guard and
require regressions for missing, empty and identically malformed pairs.
Check valid unchanged and updated documents and a single broken write
against the same expectations in both snapshots.
