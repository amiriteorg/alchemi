# 0046. Incremental local repository graph

Accepted for opt-in CLI development. Extends [0005](0005-repository-audit.md)
and [0038](0038-local-git-review.md). See [release ownership](../release-0.1.0.md#responsibility).

## Context and decision

Developers need a way to ask which tests and callers depend on a source
without replaying every parser on every edit. Reuse the existing import
resolution and reverse traversal. Only `index` persists a graph. No checkout
configuration can select its cache. No model or candidate code runs.

- `alchemi-graph` depends on core and Serde. It owns in-memory facts,
  resolution, candidate call links and impact traversal. The existing
  review, repair and challenge paths share its import algorithms. They
  continue to derive evidence directly from their own snapshots.
- `alchemi-adapters` extracts simple named declarations, literal module
  references, calls and route sites from Tree-sitter nodes. It receives
  text and relative paths. It has no database access.
- `alchemi-cli` handles file selection, SQLite, reporting and invalidation.
  The command expects an existing, trusted private cache directory outside
  the canonical project root. Other commands never open this database.

Keeping everything in memory would require reparsing across invocations.
A mutable file per module would complicate deletion, failed updates and
reader consistency. SQLite adds a bundled C build but provides a single
transaction and one disposable database per project. A service would
introduce a lifecycle and network boundary that this command does not need.

## Refresh and integrity

Name each file `alchemi-graph-v1-<root SHA-256>.sqlite3`. Initialize a
private temporary database and persist it without overwriting an existing
file. Reject project-local directories, symlink databases and mismatched
schema or root identities. On Unix reject hard links and group or other
permission bits. The operator owns the directory, database and sidecars.
Never use a cache supplied by a project or another user. Checksums detect
accidental changes and cannot authenticate a malicious cache.

Use an immediate transaction with a three-second busy timeout. Read the
visible regular files, compare SHA-256 content digests and parse only new
or changed sources. Remove stale rows. Recompute resolution across the
current path and symbol sets. This also handles a newly created module or
a second definition making a previous link ambiguous. Write changed rows
only. A row checksum covers path, input digest and the complete serialized
facts including targets. Propagate impact from changed sources and rows
whose links changed. Test reachability is only a static hint.

Re-read the inventory and contents before commit. Parse, link, integrity
or snapshot failures roll back the transaction. Concurrent modifications
that disappear between reads cannot be detected. Use a stable checkout.
There is no background process. The JSON snapshot ID covers ordered
paths and content hashes. Two identical projects can share this ID while
their cache files remain separate. The SQLite views `symbols`, `calls`,
`imports` and `routes` expose each site's JSON and relative path.
Treat the database as sensitive project metadata. The index excludes
source bodies, arbitrary argument values and raw route paths. It retains
supported module specifiers and source identifiers.

## Coverage and limits

Web relative paths and Python dotted names use the audit resolvers.
Simple web package and Swift module names are recorded without fetching
packages. A direct call gets a candidate only for a unique matching name
in its file or among its directly imported files. Swift uses unique names
in the same directory. Qualified calls retain a name without a resolved
target. The index cannot establish lexical binding, aliases, dynamic
dispatch, Swift target membership or overload selection. Receiver-based
routes recognize literal paths on app or router registrations and Python
decorators. No HTTP requests are made.

Respect ignore files, omit symlinks and common dependency and build
directories. Limit input to 100,000 directory entries, 20,000 sources,
2 MiB per file and 64 MiB total including paths. Cap graph sites at
50,000 per file and 500,000 total, candidate lookups at five million
and serialized facts at 128 MiB. Keep simple names up to 256 bytes,
module identifiers up to 1,024 bytes and caller searches to 64 parents.
Unsupported constructs can leave missing sites. Parser errors fail the run.

## Dependencies and rollback

[tree-sitter-swift 0.7.4](https://docs.rs/tree-sitter-swift/0.7.4/tree_sitter_swift/)
adds local Swift parsing without Xcode. [rusqlite 0.44](https://docs.rs/rusqlite/0.44.0/rusqlite/)
provides parameter binding and transactions. Both and libsqlite3-sys use
MIT. Bundled [SQLite](https://sqlite.org/copyright.html) is public domain.
The remaining new locked dependencies, fallible-iterator,
fallible-streaming-iterator, smallvec, pkg-config and vcpkg, offer MIT
or Apache 2.0. No system SQLite installation is needed.

Stop invoking the command to roll back. Rebuild with a fresh private
directory after damage. Old caches remain under operator control.
Bump the file version for incompatible schema or parser changes.
Do not migrate data into a repository or trust old results as proof.

## Verification

Run the default CLI index tests for mixed languages, links, atomic failure,
deletions, privacy, damaged records and project isolation. Run
`make check-audit check-review check-mcp check-repair check-challenge`
with their documented images and socket. Run the Python acceptance case
and unittest in [the fixture](../../fixtures/graph) with the Python
sandbox. The TypeScript examples are syntax fixtures.

```sh
mkdir -p target/benchmarks
make check-index >target/benchmarks/index.log 2>&1
```

The ignored release test generates 250 directories with two TypeScript,
one Python and one Swift file each. After initial and unchanged runs it
alternates measurement order across 21 pairs of full rebuilds and
single-file edits. The timer includes launching the binary, both filesystem
reads, SQLite, JSON summary output and the harness decoding the result.
Fixture writes, compilation and temporary directory creation are excluded.
Check identical snapshot IDs and counts, 999 reused files, one parse
and the expected affected caller. Record raw microseconds, median, nearest
rank p95 and the sixth and sixteenth order statistics for the median
interval. The edit p95 must stay below 200 ms on this workload.
