# 0013 · Check documented calls without evaluating snippets

## Context

A generated project may arrive with usage examples and no independent
machine-readable specification. The [pricing fixture](../../fixtures/documented-pricing)
has green tests for three and twenty members. Its usage example for ten
members disagrees with the implementation. The free-form brief extractor
intentionally skips fenced code.

## Decision

Add `--examples FILE` to `audit`, `repair` and `challenge`. Each recognized
Markdown block contributes a new v1 requirement. Its ID is `DOC-L` followed
by the opening fence's one-based line number. A collision stops conversion.
The parser in `alchemi-adapters` returns literal cases and line numbers.
The CLI reads files, merges contracts and runs the existing function checks.
The report types live in `alchemi-core`. No new dependencies.

Without a JSON specification or checklist, `--examples` selects the
documented calls as the audit scope. Other prose is outside that scope.
Use a separate `--checklist` to require other promises. Explicit `--spec`
or the default repository contract and checklist always take precedence
over runtime inference and retain their requirements. Standalone examples
infer the runtime from the first selected fence. A checklist without cases
also allows this inference. Mixed runtimes are an input error.

`audit --draft --examples FILE` writes editable JSON including arguments and
expected values. Drafts convert only the selected Markdown inputs. They
ignore the repository JSON contract. Passing that JSON later with `--spec`
runs ordinary examples and loses the document digest and line tracking.
Keep drafts private. Use the original Markdown for ongoing traceability.

## Supported notation

The reader accepts backtick and tilde fences with at least three markers.
It checks the first whitespace-separated language label, ignoring case.
Other fences are skipped in full, including any nested shorter fences.
Use standalone fence lines outside block quotes. This is a line reader with
a limited Markdown grammar. It does not interpret HTML or run a renderer.

| Label | Import | Accepted one-line examples |
| --- | --- | --- |
| `js`, `javascript`, `mjs`, `cjs`, `ts`, `typescript` | `import { price } from "./src/price.mjs";` | `price(10); // => 40`, `console.log(price(10)); // => 40`, `assert.equal(price(10), 40)` |
| `py`, `python`, `python3`, `pycon` | `from shop.cart import price` | `assert price(10) == 40`, `price(10) # => 40` |

- Use one named function per block with no aliases. The module path is
  relative to the project root even for externally supplied Markdown.
  JS imports require an explicit `.js`, `.mjs`, `.cjs`, `.ts`, `.mts` or `.cts`
  extension. Python maps dotted module names directly to `.py` files.
  The selected image must be able to load the module without a host build.
- In Python console examples use `>>> ` before the import and each call.
  Put the expected literal on the following line. See the [library
  example](../../fixtures/python-library/README.md).
- JS also accepts `assert.strictEqual` with scalars and `assert.deepEqual`
  or `assert.deepStrictEqual` with structured values. An initial
  `import assert from "node:assert/strict";` is optional.
- Direct literal calls also support [typed rejection annotations](0026-expected-errors.md)
  such as `// => throws RangeError` and `# => raises ValueError`.
- Use JSON literals with quoted object keys. Simple single-quoted strings
  without escapes and trailing commas are also accepted. Use `True`,
  `False` and `None` in Python. Use values within the runtime's JSON range.
  Object keys must be unique. JS numbers must have magnitude below 2^53.
  Comparison follows [function case semantics](0005-repository-audit.md).
- Blank lines and whole-line comments are ignored. Each case runs independently.
  Assertions describe desired JSON outputs. The code in the fence is never
  run. A passing result says nothing about the syntax of a snippet, console
  formatting, reference identity, hidden state or undocumented behavior.
- Any unsupported statement, missing result or invalid import leaves the
  entire selected block unverified with the first unsupported line. Use a
  reviewed contract for expressions, setup and stateful interactions.
  Empty documents, unclosed fences, mismatched runtimes and missing
  language selections are input errors. Static review cannot pass.

The existing 2 MiB document, 100 requirement, 32 execution slot and 16 KiB
case limits apply. Each selected block is limited to 512 nonempty lines,
16 KiB per trimmed line and 32 calls. Literal nesting is bounded at 32.
A block with more than 32 calls is unsupported as a whole.

## Evidence and compatibility

Reports with this option add `examples.id`, a fingerprint of the full
document, and `examples.entries`. Each entry contains `requirementId`,
`line`, `exampleLines` in case order and, for an unsupported block,
`unsupportedLine` with no cases. Project test gaps use the existing
`testing.missed-case` rule. Normal reports omit example arguments and
answers, including numeric mismatches. Paths, export names and line
numbers remain visible. The snapshot binds the document, extracted
requirements and source files. Repairs still need a reproduced failure
and two successful candidate runs. A mutation witness names the same
case in two audits.

MCP operators may add `--audit-examples /absolute/path/to/usage.md` to
`--audit-spec`. The client cannot choose documents. Startup configuration
controls execution as before. The server checks trace ordering, block IDs,
case counts and unsupported outcomes against the appended requirements.
Repository-authored examples can repeat implementation mistakes. Keep an
independent copy of the expected behavior outside the checkout.

Existing commands without the option keep their JSON shape, snapshots and
exit codes. Upgrade strict clients before enabling the optional field.
Remove the option to roll back and take a new snapshot. Run `cargo test
--locked -p alchemi-cli --test examples` and `make check-examples` for CLI
and live checks including the MCP client.
