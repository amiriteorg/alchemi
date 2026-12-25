# ADR 0236 — One process can hold the base of many gate runs

A workflow checks dozens of parts against one base, often at the same time.
[ADR 0235](0235-read-the-base-once.md) reads that base once per run, so every
part still pays for the whole project. In a large monorepo that is 3 of the
3.5 seconds of a run.

## Decision

Add `alchemi serve`, a process that keeps bases in memory, and let
`alchemi gate --server SOCKET` ask it. A run without `--server` does not change.

**Share only the base.** That is its text, what each of its files shows and its
links. The key holds the repository, the commit ID, the exclusions and the size
limit. A commit ID names its content, so an entry can't become outdated.
Worktrees share their repository. A clone has its own entry.

**Read the rest for each request.** Branch names, history, rules, changed files
and an earlier decision never outlive a request. No finding or decision is
kept. This revises "never retain parser results across requests" in
[ADR 0223](0223-paired-syntax.md) for the unchanged files of one commit.
[ADR 0046](0046-incremental-graph.md) keeps its database out of repair proof
because a file can be old or edited. An entry here can be neither, since the
same build derived it from Git and it never leaves the process. Evidence for a
closed finding still comes from both commits, as
[ADR 0233](0233-repair-evidence.md) requires.

**Answer with a decision or not at all.** The client parses its arguments and
sends them with the digest of its scanner. The server returns the output and
the exit code. In every other case the client decides by itself: no server,
another build, an error, a crash, five silent seconds or a reply it can't read.
So a failure costs time and never changes a result. Wrong input gives the
same message with and without a server. The client says why it did not use the
server, on standard error and after the decision.

**One limit for the index.** `--memory-mib` caps the bases that are kept, with
1,024 as the default. Count what each one holds on the heap and round up like
an allocator. Drop the longest unused base before a new one is added, but never
one that a request works with. A base that does not fit is used by the requests
that wait for it and then forgotten. Read one base at a time, because it counts
only when it is complete. `--status` reports the current and the highest number
of bytes, hits, misses and evictions.

**One user.** The socket is private, and its folder has to belong to the user
and to nobody else. Client and server both check that. The client also refuses
a socket inside the project, where the author of a change could replace it.
Neither uses the server while a variable such as `GIT_DIR` points Git
elsewhere. There is no network listener and nothing is written to disk except
the socket and an empty lock file. Messages of a crash can quote source text,
so the log names only the place in the code.

## Alternatives

A cache on disk would survive a restart. It would also need versions, eviction,
locks and a defense against edits, and it would leave source text behind. A
thread pool inside one `gate` call for all parts can't work, because parts
finish at different times and in different processes.

## Limits

The cap covers the index and not the whole process. A base that is being read,
the changed files of up to eight active requests and free memory that the
allocator keeps come on top. At most eight requests compare at a time.

An agent that runs as the same user can replace the socket, just as it could
replace the `alchemi` program. Keep the socket away from agents whose work is
checked. Whoever can use it can ask about every repository its owner can read.

`alchemi review` and `alchemi ci` do not use the server. Windows has no such
command.

## Verification and rollback

`tests/gate.rs` repeats every command through a server and compares the exit
code, the output and the messages. Run it with
`cargo test --locked -p alchemi-cli --test gate --test serve`, the `cache` unit
tests, `cargo test --locked -p alchemi-core --lib --test heap` and the ADR 0235
suites. They cover sharing between worktrees, each way a server can fail, the
limit and the access checks. The `heap` test asks a counting allocator whether
the counted bytes ever fall below the real ones. `make check-gate` runs the
first command and checks the benchmark.
Stop passing `--server` to roll back. There is no state to migrate.

## Local measurement

`tools/benchmark_gate.py` decides on five parts and on their merge in a
generated project of 3,000 files. These are medians of 11 runs on an Apple M5
Pro, and the time of a server includes its start.

| Run | Time |
| --- | --- |
| Five parts, each on its own | 1,475 ms |
| Five parts and the whole, each on its own | 1,930 ms |
| All six through a new server, one after another | 1,021 ms |
| All six through a new server, at once | 508 ms |

The index took 8.3 MiB of its 1,024 MiB limit and the process 35 MiB at most.
The benchmark stops if two decisions differ. See the
[raw data](../benchmarks/gate-3000.json).

In a TypeScript monorepo of 9,462 files, five parts took 16 seconds on their
own and the whole took 4. All six took 5.4 seconds through a new server. 40
parts at once took 4.3 seconds and read the base a single time. The index took
140 MiB and the process up to 473 MiB. That is one machine and two runs.
