# ADR 0245 — Take a change's credentials out of a text

A decision of the gate holds no value from the source. The run around it keeps
more than decisions. A test that fails prints what it compared, and the end of
that output goes into the record of the run and into the agent's next task. If a
part wrote a credential into its code, the value travels that way, next to a
finding that takes care not to show it.

## Decision

Add `alchemi redact [PATH] --base REV`. It reads a text from standard input and
writes it to standard output, with `[credential from FILE:LINE]` in place of each
credential of the change.

**Look for what the rule reports.** These are the values behind
`alchemi.security.credential-literal` in the scripts that differ from the base.
The command reads the checkout as the tests saw it, with files that nobody
committed yet. A script that does not parse is searched too.

**Know a value in each way a program prints it.** That is as the source writes
it, as the program sees it, and both of these in JSON. A key of several lines is
also known by each line of 8 bytes or more. Test runners cut long values short,
so 16 bytes in a row are enough to know a longer one.

**Leave ordinary text alone.** A value of 4 to 7 bytes counts only as a word of
its own, and a shorter one not at all. A plain word of up to 12 letters, such as
`password` itself, counts only in quotes or alone on a line. Anywhere else a gap
would show which word it was. A row of dashes is no credential.

**Give back everything or nothing.** A file that can't be read, an unknown base,
a text over 1 MiB or more than 1 MiB of credentials ends with exit code 2 and no
output. The caller must not keep the text either. Errors name files, never
values.

## Alternatives

- Put a hash of the value in its place. [ADR 0231](0231-finding-identity.md)
  already refused that, because a short value can be guessed from its hash. The
  place says what to repair.
- Take out everything that looks random. That would remove commit IDs and
  digests, and leave a password made of words.
- Do it in `alchemi gate`. A workflow keeps the output of a command in the step
  that runs it, before any gate has seen the commit.

## Limits

The command knows what the rule can report. Python, Rust, class fields, `.env`
files and values that a program puts together are not part of that. It does not
search files that the change left alone, ignored files and files under
`--exclude`.

A value stays in the text if the program changed it, for example with Base64 or
by escaping it twice. So does a piece of fewer than 16 bytes. Cut the text after
this command, not before it.

What an agent writes in its own answer is not a command's output.

## Verification and rollback

Run `cargo test --locked -p alchemi-cli --test redact`, the adapter `policy`
tests and the suites of [ADR 0045](0045-web-policies-arena.md). Compare the
output of random programs with what they print when the mark is their value. To
roll back, revert the command. A caller that keeps nothing after a failure then
withholds the output.

## Local measurement

3,000 random programs held 10,466 credentials: hexadecimal, Base64, text with
quotes, accents and escapes, and keys of several lines. Node had to agree about
every value first. Their output had 57,552 whole prints and 6,742 that were cut
short. Each time the command gave back what the program prints with the mark as
its value. Plain words were left out, as they count only in quotes.

With 64 KiB of text it takes 40 ms on an Apple M5 Pro, nearly all of it in Git.
The largest inputs that it accepts take a quarter of a second.
