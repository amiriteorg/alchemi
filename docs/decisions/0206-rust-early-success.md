# ADR 0206 — Flag Rust tests that can pass before checking a result

A machine without a device can report a passing test when the test
returns immediately. The [return probe](0113-rust-returns.md) can
observe that path for an approved input. During review, developers
also need to know which tests warrant that investigation.

## Rule

Use the Rust syntax tree already parsed for static review. Share the
native test and opening guard recognizer with the probe. A simple
opening `if` without an alternative or a `let ... else` must have a
branch containing only `return`, `return ()` or `return Ok(())`.
For the advisory, exclude a literal `if false`. Require a later
`assert!`, `assert_eq!`, `assert_ne!` or a direct `return Err(...)`
inside an `if` consequence. Follow ordinary blocks, loops and branches.
Skip nested functions, closures, async blocks and macro arguments.
The syntax pass cannot resolve aliases, evaluate configuration, infer
helper behavior or establish whether a branch ran.

Report one review-priority `testing.early-success` site per matching
test at its return line. Bind identity to the enclosing modules, test
and opening guard prefix so moving the test preserves the finding.
The digest can change with edits inside the guard. Keep source text
and identifiers out of messages. Provide fixed advice in the agent
brief and standalone inbox. Allow labels in full inventory feedback.
Keep raw findings and execution permissions unchanged by feedback.

No project code is run. Preserve index facts, test selection, probe
instrumentation and the independent execution verdict. An intentional
guard may be reasonable. Ask whether the prerequisite belongs in a
required lane and record an unavailable environment separately.

## Verification

Run the adapter tests, CLI review and Arena suites, `make check-review
check-mcp check-github-org check-arena` and the CLI `rust_test`
suite filtered to `rust_probe` with ignored tests included and the
pinned Rust image. Check an existing finding after a line shift, changed
test and guard identities, an explicit failure, and nested controls.
Compare inventory before and after against the same committed tree.

The [Rust seed](../arena-rust.json) comes from
`target/release/alchemi arena run --rust --observations`. Keep the
fixtures as text to avoid scanning them as project tests. Pin the
corpus and compare its observed locations and per-rule counts in CI.
The 90 lines include three labeled guards, two measurement fallbacks
and negative controls. These first-party examples measure regression
on known patterns. They cannot establish accuracy on unseen projects.
