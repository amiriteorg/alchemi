# 0221. Reparse valid Rust with unsupported grammar

During static review of Trigon’s compatible engine, tree-sitter-rust failed
on 14 files spanning four Rust constructs. Missing a syntax tree prevents
the review from checking imports and test bodies.

When the original tree reports an error, bound its nesting and require
`syn` to parse the whole source before a second tree-sitter pass. This uses
the already locked `syn` and `proc-macro2` packages directly for AST traversal
and byte spans. The fallback handles configured pattern fields, a leading
object lifetime, an inferred reference in a function pointer, and a range
from zero to an indexed array literal.

Preserve byte positions and line endings in the temporary parser input.
Extract evidence from the original text. Neither parser executes macros.
Reject remaining syntax errors. Runtime instrumentation still requires the
original tree to parse, and no rewritten source is saved or executed.
