# ADR 0224 — Recognize a literal ampersand in TSX text

The pinned TSX grammar can parse the plain text in `<p>Tea & honey</p>`
as an unfinished entity and leave an error under the JSX element.
TypeScript accepts that text. One such file makes an entire inventory
incomplete and withholds its review from agents.

## Decision

Reuse the single retry for typed templates. Only consider an error directly
under a JSX element in a TSX file when its bytes start with an ampersand
followed by an ASCII space. Replace that ampersand with one underscore
in the parser's private copy. Preserve the rest of the text, original byte
offsets and line endings, including any earlier import-query disambiguation.

Require a clean parse and check every changed byte against JSX text nodes
in the new tree in source order. Reject uncovered offsets and unrelated
syntax errors. Never edit the original input, suppress a diagnostic from a
complete tree or infer runtime behavior from parser recovery. Mixed grammar
errors outside this narrow case can still leave files unparsed.

Rewriting every ampersand would change JavaScript operators and valid
entities. Ignoring an entire error node could hide expressions. Reading a
project compiler would add execution and trust requirements.

Version only TSX index facts, preserving content-based snapshot IDs.
Reverting restores the earlier parser and causes older readers to refresh
these rows on their next lookup.

## Verification

Run the CLI scan, policy and index suites, the graph and adapter tests,
`make check-typescript check-index check-audit check-review check-repair
check-challenge check-mcp` and the full profile. Test multiple elements,
CRLF, Unicode, import links, rule locations, mutation offsets, stale index
rows, ordinary entities, operators and malformed code.
