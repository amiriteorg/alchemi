# ADR 0239 — Keep one file from stopping a review

The 16 bytes `(<>&c</>A=[:t];}` in a `.tsx` file kept every earlier version
busy without end. The parser looks for the cheapest repair of broken code, and
here it never finds one. Its memory grows all the while. In a pipeline such a
file could come from any agent, and from the author of any pull request.

Nested code was slow for another reason. The parser's `parent` function
searches from the root of the file. To name the function around a finding we
called it once per level, so the time grew with the square of the depth for
each finding. An 11 KB file with 1,000 nested blocks took 9 seconds, and one
with 1,000 nested test suites more than a minute.

## Decision

Give each text a limit: 30 seconds, and one progress report of the parser per
byte. The parser reports after every hundred steps, so the second limit does
not depend on the machine and stops short broken files at once. Every call of
the parser goes through one function for this.

A file that reaches a limit counts as unread, like one with a syntax error. The
report names it, the review stays incomplete, and a gate fails with a
`syntax.parse` task for the part that wrote it.

Find everything around a node in one pass from the root. Look at the macros in
Rust code from their call instead of asking each group of tokens where it is.

## Alternatives

A time limit alone would hold up every review of such a file for 30 seconds,
again in each round of a repair. A limit on the depth would refuse valid code:
Alchemy has a generated type with 19,312 levels.

## Limits

A file that needs about 30 seconds can be read on one machine and not on
another. The slowest real file that we know needs 0.6 seconds.

The parser also needs very long for a few valid texts that nobody writes. In a
script with hundreds of `-await` in a row it cannot tell a name from an
operator, and such a file is unread now.

With a finding on every level, the time still grows with the square of the
depth. A gate takes 3 to 7 seconds for 4,000 levels. So whoever runs one still
needs a time limit of their own, as the Wrangler has.

## Verification and rollback

Run the adapter tests `bounded` and `nested` and the CLI scan, review, gate
and index tests. For a change to a lookup, compare the facts of many real files
before and after. No report or cached row changes, so a rollback needs nothing.

## Local measurement

| Code | Before | Now |
| --- | ---: | ---: |
| 1,000 nested blocks with `debugger`, 11 KB | 8.8 s | 0.08 s |
| 1,000 nested suites with `it.only`, 37 KB | over 60 s | 0.3 s |
| 1,000 nested Rust modules with a test each, 35 KB | 29 s | 0.3 s |
| Every fact from 55,114 Rust files | 51 s | 40 s |

The parser needed at most one report for 30 bytes in 102,174 real script files.
In 587,197 broken versions of real script, Python and Rust files it needed one
for 17 bytes. Four of 88,000 random programs never ended before.

For 159,843 script, Rust and Python files, all findings, links and identities
are the same as before.
