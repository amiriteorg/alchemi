# ADR 0211 — Measure focused tests against independent labels

The web seed has one focused-test finding. It cannot tell users which
forms of focused tests the reviewer misses. Add a dedicated, opt-in
`arena run --jest` measurement and [publish the results](../arena.md)
beside the web, specialist, Rust and repair baselines.

## Source and scoring

The [cases](../../fixtures/arena/jest/cases.json) adapt the entire
[no-focused-tests suite at v29.0.1](https://github.com/jest-community/eslint-plugin-jest/blob/0206a8aaa1f8bc31a5bec051cb6c51d043637566/src/rules/__tests__/no-focused-tests.test.ts).
The source file's SHA-256 is
`315ab9d08746aea091180d2d75cfb81ed400e3bc8bbce29080183b713fa3daf3`.
Retain the [MIT notice](../../fixtures/arena/jest/LICENSE) in source and
the embedded JSON attribution. No upstream module is imported or executed.

For each of the globals, imports and aliases groups in source order, number
valid and invalid examples separately from one. Store a synthetic filename,
the code string and each expected error's one-based line. Dedent multiline
strings and retain interior blank lines. Valid examples have no error lines.
Retain the duplicate across groups and both errors in the same file.
No suggestions, fixes, columns or plugin settings enter the scanner.
Keep the configured global alias in the denominator even though it requires
information unavailable to the syntax check.

Reuse the ordinary web analyzer and score only the rule labeled by the
upstream suite. Include configuration, ordered labels, names and sources
in the fingerprint. Preserve the [existing static protocol](0045-web-policies-arena.md)
including opt-in observations and exit 1 for any difference. Exit 2
cannot be used as evidence. Existing modes and the three-report JSON
from `tools/arena.mjs` remain unchanged.

## Guardrails and release refresh

Run the [0065 checks](0065-arena-repairs.md), CLI Arena and policy tests
with ignored cases enabled and the Arena unit tests. The CLI tests pin
all static Jest and Rust locations and scores to the reference, excluding
host and time. The Node tests independently reconcile the upstream labels
against observations and misses, then verify the public table. A changed
finding requires review even when the totals are unchanged.

For each release use a trusted, clean checkout and build once with
`make build`. Follow the [repair setup](../../README.md#benchmark-verified-repairs)
for pinned images. Capture new files in a private temporary directory.

```sh
out=$(mktemp -d)
node tools/arena.mjs > "$out/arena.json"
target/release/alchemi arena run --rust --observations > "$out/arena-rust.json"
target/release/alchemi arena run --jest --observations > "$out/arena-jest.json"
target/release/alchemi arena run --cargo --observations > "$out/arena-cargo.json"
target/release/alchemi arena run --parts --observations > "$out/arena-parts.json"
```

Check each exit independently. Only the current Jest and Cargo baselines expect 1.
Compare each candidate to the saved JSON, including individual misses,
images, version, host, timing, sample counts and fingerprints. Investigate
any shift before replacing references. After review, update the five
JSON files in docs, regenerate the Markdown tables with
`node tools/arena-table.mjs`, update the interpretation and rerun the gates.
Never rewrite baselines during CI. Keep timing claims limited to the
environment and sample reported. Roll back by reverting the benchmark,
report and references together. Project scan results are unaffected.
