# ADR 0138 — Literal tool versions for selected Python tests

## Decision

Some test suites copy a table of pinned tool versions before any assertions
can run. Allow only an explicitly reviewed `versions.env` file in the v1
[manifest](0095-test-input-manifests.md) or a [fixture comparison](0103-fixture-comparisons.md).
Preserve the visible path rules, regular Git mode 100644, lowercase SHA-256
of the complete committed blob, selection digests and total budgets.
The standalone `--fixture` flag and shell and image roles exclude this file.

The host and Python guest require 1 to 8192 bytes of printable ASCII and
LF. Ignore blank lines, surrounding spaces and comments starting with
`#` on their own or after a space. Require at least one assignment.
Keys match `[A-Z][A-Z0-9_]*_VERSION` and occur once. Require a literal
equals sign followed immediately by three dot-separated groups of one
to six decimal digits. Allow a leading `v` and an `rc` suffix followed by
one to six digits, as in `v1.2.3` and `1.2.3rc4`. Reject quoting, expansion
and additional statements.
Static input review classifies malformed replacements as invalid.

Stage the bytes as a non-executable file. Alchemi never evaluates them or
imports them into the environment. Tests can still read and interpret the
whole file. Review comments for private data too. Keep historical
`unsupported` missing-input hints for these paths. Name-only inventory
cannot validate contents and changing that hint would break exact replay.
No discovery or approval changes are automatic.

## Verification and rollback

Run the 0107 checks plus `make check-python check-mcp` and the CLI
`test_input_review` suite. Compare identical tests with and without a
reviewed pin, including a dirty checkout. Verify invalid content and stale
digests fail before execution. Older binaries reject the new pins.
Remove them and regenerate any affected approvals before downgrading.
