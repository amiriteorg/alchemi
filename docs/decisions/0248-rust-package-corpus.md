# ADR 0248 — Plant defects in a Rust workspace

The rules of [ADR 0247](0247-rust-packages.md) need whole packages. A defect can
be a missing word in one manifest, and its finding is in the code of another
package. The other Arena corpora have single files or a team plan, so they can't
show whether such a rule finds the right place.

## Decision

Add `alchemi arena run --cargo`. It holds a workspace of five packages that keep
a log of tides, in one text file with each path above its code. A second file
has 23 changes to it, each with one defect, and the lines where a review has to
report it.

Arena applies one change at a time to a fresh copy and reviews all of it. It
asks the code of a normal review and runs neither Cargo nor anything from the
workspace. The workspace without a change is a case too, and nothing may be
reported there.

A change names a text that occurs once in its file, so a corpus that no longer
fits stops the run. A label has the name of the change, the file, the line and
the rule. If a file can't be read, stop without a score.

Score only the seven rules of ADR 0247. Lines count once, although each change
has a workspace of its own, and manifests don't count.

**Labels come from the planted code, and a compiler confirmed them.** The
workspace compiles in each of 24 builds, with every package alone and with its
features on and off, and its tests pass. For a label about a feature, `rustc`
reports a missing name or an unknown feature in that line. For any other label
Clippy names the line. Nine of the ten changes about features break a build of
one package. Five of these still pass `cargo check --workspace --all-targets`,
so a CI that only builds the whole workspace would let them through.

Keep both known misses in the public report. They need to know what
`file.write_all(..)` writes to.

## Alternatives

Defects from the history of real projects would be better evidence. Here each
defect has to stand alone, and a real workspace is seldom free of findings or
small enough to read.

Running Cargo in the benchmark would check each label again on every run. It
needs a guest and the network, and the labels only change together with the
corpus.

## Limits

One author wrote the workspace, the changes and the rules. So the score shows
that the rules still work, and nothing about other code. The corpus has one or a
few defects of each kind and only shapes that somebody thought of.

## Verification and rollback

Run `cargo test --locked -p alchemi-cli --test arena --test cargo` and
`node --test tools/arena.test.mjs`. The CLI tests pin the corpus ID and the
counts of each rule. They also build a Git repository, commit each change and
ask the real `alchemi review`, which has to give the same places. The Node tests
plant each defect again and compare the labels and lines with the raw report.

Refresh the reference as in [ADR 0211](0211-independent-arena.md). To roll back,
revert the option, the fixtures and the report together. No other command uses
them.

## Local measurement

The first run found 24 of 27 labels and reported nothing else. A file that
`OpenOptions` opens was missing from the table of operations. With it the rules
find 25. Other programs kept the machine busy during the reference run, so its
times are high.
