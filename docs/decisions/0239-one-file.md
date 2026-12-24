# ADR 0239 — Keep one file from stopping a review

The 16 bytes `(<>&c</>A=[:t];}` in a `.tsx` file kept every earlier version
busy without end. The parser looks for the cheapest repair of broken code, and
here it never finds one. Its memory grows all the while. In a pipeline such a
file could come from any agent, and from the author of any pull request.

## Decision

Give each text a limit: 30 seconds, and one progress report of the parser per
byte. The parser reports after every hundred steps, so the second limit does
not depend on the machine and stops short broken files at once. Every call of
the parser goes through one function for this.

A file that reaches a limit counts as unread, like one with a syntax error. The
report names it, the review stays incomplete, and a gate fails with a
`syntax.parse` task for the part that wrote it.

## Alternatives

A time limit alone would hold up every review of such a file for 30 seconds,
again in each round of a repair.

## Limits

A file that needs about 30 seconds can be read on one machine and not on
another. The slowest real file that we know needs 0.6 seconds.

## Verification and rollback

Run the adapter tests `bounded` and the CLI scan, review, gate and index tests.
No report or cached row changes, so a rollback needs nothing.

## Local measurement

The parser needed at most one report for 30 bytes in 102,174 real script files.
In 587,197 broken versions of real script, Python and Rust files it needed one
for 17 bytes. The densest valid code that we could write, `-await -await`,
needs one for 1.2 bytes. Four of 88,000 random programs never ended before.
