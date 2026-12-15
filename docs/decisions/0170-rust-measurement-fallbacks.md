# ADR 0170 — Missing measurements in Rust tests

## Problem

A test can accept a broken measurement as a real improvement. If a
baseline is 100 and a second read fails, replacing it with zero gives
a decrease of 100. A check requiring at least 10 can pass without
evidence of any change.

## Decision

Add `testing.zero-fallback` to static Git review. Use the same parse as
[Rust dependency discovery](0055-build-links.md) and the direct
`#[test]` selection from the [return probe](0113-rust-returns.md).
Keep the syntax index, test plans, execution inputs and approvals
unchanged. This rule never runs Rust, executes a macro or emits a patch.

Follow simple immutable bindings within the outer test block. Look for
an earlier reading minus a later reading from the same call expression
or the same local closure. Match the input expression exactly, up to
1,024 bytes. A checked first reading is allowed. The second must use
`unwrap_or` with a recognized zero literal or `unwrap_or_default()`.
Follow a named decrease, including simple multiplication or division,
to a lower bound in an `assert!` or a less-than guard that returns
`Err`. The macro case recognizes a bare name or a difference of two
names compared to one name or number. No macro expansion is involved.

Report the fallback line once per test. Match shifted findings by
hashing the enclosing module names, function name and input expression.
Do not export the source, identifiers, arguments or assertion messages.
Count occurrences using the normal review comparison. An inventory
can include an existing warning even when the change adds none.

## Scope and compatibility

Review priority only. A new review item can change exit 0 to exit 1
with the existing version 1 schema. It adds no blocker. A static
review keeps behavior unverified. A default may be meaningful, and
other checks may already reject a missing measurement. Confirm by
injecting a read failure. The rule cannot resolve types, model side
effects, inspect arbitrary macros or follow helpers, mutable values or
nested control flow. A clean report cannot establish test quality.

Both agent readers use fixed prompts. Upgrade the readers with the CLI
to see targeted advice. Older readers give generic guidance. Reverting
this change and refreshing both snapshots restores previous behavior.
No data migration is needed.

## Verification

Run the adapter and CLI review tests, the organization and agent
suites, and the dependency and return-probe checks. Compare the same
snapshot before and after the change. Verify a shifted finding, a
replaced test, a corrected test, an increase, unrelated readers, and
an error-propagating control. Use simulated measurements separately
to test whether a reported risk can cause an incorrect pass.
