# ADR 0052 — Compile accepted findings to local Tree-sitter rules

## Context

The [specialist passes](0047-specialist-review.md) link a caller to a
specific declaration. A later change may move the implementation to a
package or lose the link. A team that has reviewed repeated occurrences
can ask for a reminder when the same call pattern returns.

## Decision

The CLI replays inspection on a fresh, bounded source inventory. It
requires the original source snapshot and 2–32 distinct accepted IDs on
different file/line pairs. They must share a specialist rule, language,
target symbol, file and declaration line. A postmortem reference allows
one site. It is an operator assertion of 1–64 ASCII letters, digits,
dots, underscores or hyphens. Alchemi neither authenticates the reference
nor contacts an incident tracker. Route finding IDs now bind the required
middleware. Refresh older route IDs with a new inspection.

The in-memory `alchemi-compiler` crate lowers the citations to a typed
Tree-sitter predicate. It reuses the adapters' loop, single-argument
forwarder, explicit main actor and missing middleware annotations. The
predicate selects an exact identifier and language family. Simple ASCII
names up to 128 bytes are supported. The compiler builds a matching
example and a near miss, parses both and checks the accepted sites before
rechecking the source inventory. No third-party dependency is added.

The rule ID hashes the versioned pattern. Finding IDs distinguish
occurrences by file and enclosing symbol, independently of line shifts.
The installed rule matches a syntax shape without graph resolution.
Aliases can evade a match and shadowing can produce false positives.
This yields a medium review item. It provides no runtime verdict or patch.

[ADR 0244](0244-boundary-rules.md) adds a pattern for private files. Its rules
come from a decision of `alchemi gate` instead of an inspection.

## Storage and trust

Compilation prints JSON unless the operator adds `--install`. Install one
new file in `.alchemi/rules/` with a temporary file and a no-clobber
publish. Use a stable working tree. Only real directories and up to 64
regular rule files of at most 8 KiB each are supported. Route checks in
one set share a middleware name. A rule contains a version, ID, pattern,
source snapshot hash, sorted accepted IDs, optional incident reference
and generated controls. It includes the selected symbol and middleware
name. It omits application snippets, route strings, arguments and raw
review prose.

Each load validates the closed format, filename, ID and control sources
and reruns the controls. Rules are data. There is no shell, arbitrary
query, regex, plugin or model execution. The ID identifies the predicate.
It cannot authenticate the approvals in a file supplied by someone else.
Review rule changes like other project policy. Removing a file retires
its rule. `rules test` rejects an empty directory.

## Consumers

- `scan` uses installed rules in JSON and SARIF, including diff scans.
  Without rules, source selection and built-in finding IDs stay unchanged.
  An active Python or Swift rule adds that language to the scan. A rule reads
  only files of its own language, so a web rule skips Rust and manifests.
- MCP diff and patch previews bind cached findings to the rule set.
  Python and Swift previews are static. Only the original web inputs can
  reach npm. The optional authoring tools expose paired citations and
  tested previews without allowing installation.
- Git review and CI read the committed comparison base's rules once for
  both snapshots. A file that does not parse is a finding there, and the
  rules still check the other files. Nightly reads the chosen head. A
  proposed rule can take effect after merging. Static review includes Swift
  when a Swift rule is present. With `--spec`, review keeps the existing
  runtime input scope. Run a separate static review for Swift. Standalone
  `audit` and repair proofs retain their own policies and contracts.

## Evidence

The [inventory fixture](../../fixtures/rule-compiler) has two repeated
callers and a one-off control. Its isolated Node tests count requests.
The CLI tests replace both callers and remove the original helper. They
check the new site in diff scans, hashed SARIF and CI even when the
candidate deletes the rule. Separate tests exercise stale IDs, mixed
declarations, changed guard names, altered controls, symlink rejection,
rollback and Python and Swift matches. The stdio test also checks that
the tool cannot install a preview or reuse a stale rule set.
