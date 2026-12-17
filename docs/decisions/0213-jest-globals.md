# ADR 0213 — Declare Jest global aliases in project policy

The [independent Jest corpus](../arena.md) includes `context.only()`.
The same spelling can mean an unrelated method in another project.
Accept an optional table in version 2 of `.alchemi.toml`.

```toml
version = 2
[project.jest_globals]
context = "describe"
```

Keys are case-sensitive ASCII names of at most 128 bytes. Allow letters,
digits after the first character, underscores and dollar signs. Limit the
table to 32 entries. Values must name one of `describe`, `test`, `it`,
`fit` or `fdescribe`. Reject those five keys and `require` to preserve the
built-in bindings. Never follow alias chains or load a Jest configuration.

## Who supplies the map

- Local scan, audit and agent checks use project configuration. Extend
  [0212](0212-focused-tests.md) only for unbound identifiers on recognized
  test paths. Explicit imports and local declarations take priority. A
  global alias cannot add an export to a Jest namespace. Existing direct
  calls, rule IDs and finding fingerprints stay unchanged.
- Static Git review reads the map once from the same commit as the
  [local rules](0052-rule-compiler.md). Apply it to both sides, including
  working comparisons. Full inventory uses the selected head. A separate
  PR comparison uses its merge base. Never import rule suppressions,
  middleware settings or runtime permissions from that file. A present
  base configuration must be a regular, valid file within the 2 MiB limit.
  Fail without emitting configuration values or a partial verdict if it
  cannot be read. Previously Git review ignored this file entirely.
- Include sorted alias pairs in local audit and preview identities. Reject
  a policy change during a run. Empty and absent maps keep previous IDs.
  Git review already identifies the policy commit. Keep its file hashes
  and runtime approvals unchanged. A static finding gives no execution proof.

## Verification and rollback

Run the [0212 suites](0212-focused-tests.md), CLI init, audit and policy
tests, and `make check-mcp check-sandbox check-audit check-review check-repair`.
Test a stale preview, both sides of Git review, inventory and policy errors.
Compare JSON and SARIF over the same upstream snippets in the CLI scan tests.
Keep the unconfigured Arena miss visible and report configured results
separately. Before downgrading, remove the optional table from project
configuration and refresh local previews. Older clients reject unknown keys.
