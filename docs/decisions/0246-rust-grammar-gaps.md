# ADR 0246 — Read more valid Rust

The Rust grammar rejects valid code too. [ADR 0221](0221-rust-grammar-retry.md)
has `syn` check such a file and then hides the odd places from the grammar, but
it knew only four forms. Of 43,175 Rust files, 1,852 stayed unread. One of them
is enough to leave a review incomplete. That was so for 10 of 28 workspaces,
clap among them.

The retry also had a flaw. `syn` calls itself for each level of nested code. The
limit for that looked at the tree of the grammar, which has no levels where the
grammar gives up. 30 KB of nested parentheses with an attribute on each level
used up the stack and ended the program, and `alchemi serve` with it.

## Decision

Keep the retry and close each gap that real code showed:

- attributes on a value, a parameter or a field of a pattern
- words such as `raw`, `gen` and `union` as names, and `f32::<_>(a)`
- empty and open lists such as `A::<>`, `T:` and `T: Copy +`
- bounds on `()`, bounds on the type of a macro and `struct A<T> where T: B;`
- `Vec::<u8>` as a type, `A<-5>`, `fn(&_)` and `dyn 'a + B`
- `a as T <= b`, `0..[1, 2][n]`, `break &mut a`, `let A { 0: b } = c` and
  `A { b, .. } = c`
- `safe fn` and `pub type` in an `extern` block, `~` in the call of a macro, and
  whatever stands between the braces of `macro_rules!`

`syn` has to accept the whole file, and then the grammar has to read the changed
copy without any error. So wrong code next to a gap stays an error. The copy is
as long as the source, and every name, line and text still comes from the
source.

Count the open tokens before `syn` starts. A token can only be inside of those
since the last separator in each group around it. A file with more than 1,000 of
them, or with more than 250,000 tokens, counts as unread. `syn` runs on a thread
with a stack that is large enough for the rest. The end of that thread also
frees everything that it kept about the text.

## Alternatives

The grammar is the newest release. A fork needs upkeep, as
[ADR 0240](0240-grammar-gaps.md) says, and `syn` alone can't replace it. The
rules and the identity of findings use Tree-sitter nodes. A package that makes
the stack longer on demand would be one more dependency with assembly code, for
files that nobody writes.

## Limits

These stay unread: `const impl`, `box` in a pattern, `where fn(A) -> B: C`,
`a as T <<= b`, `macro_rules ! a`, an attribute on a closure parameter without a
type, a few odd literals in the call of a macro, and syntax that is not stable.
`syn` itself refuses `pub impl`, templates and a file that begins with the
`---` lines of a Cargo script.

Only files that the grammar rejects have a limit for tokens. In 43,163 files, 26
had more than 1,000 open tokens, and the grammar reads all of those. The 1,874
files that need `syn` had at most 289 open tokens and 93,172 tokens in all.

## Verification and rollback

Run the adapter tests `rust_forms` and `nested` and the CLI review, trace and
gate suites. For a change to this module, compare the findings of many real
files before and after, and nest each form that it knows. No report or cached
row changes its form, so a rollback needs nothing.

## Local measurement

| Rust files | Unread before | Unread now |
| --- | ---: | ---: |
| Eight projects such as clap, Tokio and Alchemi, 1,773 | 13 | 0 |
| 24 workspaces of public repositories, 7,288 | 95 | 48 |
| 1,342 packages from crates.io, 34,114 | 1,744 | 34 |

Of the 82 files that are left, 44 are tests of rustfmt for odd code. Another 28
are invalid or templates. No finding was lost.

| Code | Before | Now |
| --- | ---: | ---: |
| 30 KB of nested parentheses with attributes | ends the program | unread, 16 MB |
| 2 MB of values after one attribute | 7.7 s, 1.6 GB | 2.2 s, 0.8 GB |

Listing all findings of the 24 workspaces took 9.7 CPU seconds with both
versions.
