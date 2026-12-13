<img src="assets/icon.svg" width="56" height="56" alt="">

# Alchemi

Alchemi checks local code changes and returns findings that a developer, coding agent, or CI job can act on. Each finding includes a file, line range, evidence, impact, and stable ID.

The default scan checks JavaScript, TypeScript, JSX, and TSX locally with Tree-sitter. It needs no API key, model, or project dependencies. You can also run the TypeScript compiler explicitly or import existing analyzer reports.

## Try it

With Rust installed through rustup, a C compiler, and Git available, run from a clone of this repository.

```sh
cargo build --locked --release
./target/release/alchemi scan fixtures/profile
```

This example intentionally exits **1**. It finds the image without alternative text in [avatar.tsx](fixtures/profile/avatar.tsx#L3). The other two images have explicit alternatives, including an empty one for a decorative image.

```sh
# Scan a directory and write SARIF 2.1.0
./target/release/alchemi scan fixtures --format sarif > report.sarif

# Check changed files in a local Git checkout
./target/release/alchemi scan /path/to/project --diff HEAD --format json
```

| Exit | Meaning |
| --- | --- |
| 0 | No findings in the selected files. An empty selection prints a notice on stderr. |
| 1 | Scan completed with findings. |
| 2 | Invalid input or incomplete scan. See stderr. |

JSON is the default. It contains an array sorted by relative path and source position. SARIF carries the same IDs in `partialFingerprints["alchemi/v1"]`. Built-in IDs hash the rule, relative path, enclosing symbol when available, syntax tokens and duplicate occurrence. Blank lines and comments above a match leave its ID unchanged. Moving a file or changing matched tokens can change it.

## Built-in rules

| ID | What it reports |
| --- | --- |
| `alchemi.quality.focused-test` | Direct calls to `test.only`, `it.only`, or `describe.only` that may skip the rest of a suite |
| `alchemi.quality.debugger` | A debugger statement, excluding comments and strings |
| `alchemi.accessibility.img-alt` | A JSX `img` with neither an `alt` attribute nor spread props |

These checks inspect syntax. They cannot resolve shadowed test helpers, decide if an image description is useful, or infer what a spread supplies.

To disable a check, create an optional `.alchemi.toml` in the directory being scanned. Unknown keys and rule IDs are errors.

```toml
disabled_rules = ["alchemi.quality.debugger"]
```

## TypeScript diagnostics

Pass the path to a **trusted** TypeScript compiler module with Node on your PATH. For example, from a checkout with TypeScript installed in `node_modules` you can check the included fixture.

```sh
export TYPESCRIPT="$PWD/node_modules/typescript/lib/typescript.js"
./target/release/alchemi scan fixtures/typescript --typescript "$TYPESCRIPT"
```

The example reports `typescript.TS2322` at line 2 of [order.ts](fixtures/typescript/order.ts). The function promises a number but returns a string. The report includes the diagnostic code and column and omits compiler messages that could reveal source literals.

The compiler reads the root `tsconfig.json` and checks the whole project, even in diff mode. Alchemi asks for diagnostics without emitting JavaScript or build metadata. Use a leaf project without project references. Configuration errors, a missing compiler, and checks exceeding 30 seconds exit with code 2. Only use this option with a trusted compiler and checkout. Node runs with your permissions and TypeScript may read referenced files outside the scan directory.

## Combine existing reports

These flags import existing JSON files offline. They do not launch the scanners. The following example combines three **synthetic** report findings with the three built-in fixture findings.

```sh
./target/release/alchemi scan fixtures \
  --semgrep-report fixtures/reports/semgrep.json \
  --gitleaks-report fixtures/reports/gitleaks.json \
  --osv-report fixtures/reports/osv.json \
  --format sarif > combined.sarif
```

| Input | Accepted report | Result |
| --- | --- | --- |
| `--semgrep-report` | JSON with `results` and empty `errors` | Rule ID, line range and mapped severity |
| `--gitleaks-report` | JSON array of current-file matches | High priority, no matched text, secret value or author |
| `--osv-report` | OSV-Scanner JSON with package vulnerabilities | One result per package advisory at line 1 of the manifest. Medium is the default triage priority for every advisory. |

Report arguments are relative to the calling directory. Paths **inside** reports must be relative to the scan root or absolute paths under it. Regenerate reports for the current checkout. Alchemi does not check report freshness. Missing, ignored, or symlinked targets cause exit 2. Diff mode keeps only selected files. The `disabled_rules` setting applies only to built-in checks.

Inputs are limited to 2 MiB per report and 10,000 external findings in total. Output can include filenames, rule IDs, package names, and versions. Review it before sharing. External IDs use path, rule ID, sanitized evidence and occurrence order. The same issue reported by two tools stays visible under both rules.

## Scan boundaries

- `--diff REV` runs at the Git root. It checks whole files changed against a commit, including staged, unstaged, and non-ignored untracked files. Deleted files are excluded. Existing findings elsewhere in a changed file can appear.
- The scanner respects local ignore files, skips symbolic links, and excludes `.git`, `node_modules`, `target`, `dist`, and `coverage`. Supported extensions are `.js`, `.mjs`, `.cjs`, `.jsx`, `.ts`, `.mts`, `.cts`, and `.tsx`.
- Supported files and configuration must be UTF-8 and at most 2 MiB each. Unreadable files and unsupported syntax stop the scan. Use Git diff mode only in checkouts whose Git configuration you trust.
- Reports can contain paths and symbol names. Review them before sharing. Alchemi does not modify the scanned files or generate patches.

## Development

```sh
make check   # formatting, Clippy, unit and end-to-end tests
make build   # optimized binary
make check-typescript   # optional, requires Node and TYPESCRIPT as above
```

See the [architecture decision](docs/decisions/0001-local-scan.md) and [fixture tests](crates/alchemi-cli/tests/scan.rs). The [external diagnostics decision](docs/decisions/0002-external-diagnostics.md) describes the trust boundaries. An MCP interface, sandbox patch verification and browser-based UX checks are planned.

## License

Alchemi is available under either the [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE) license, at your option. Third-party tooling and dependencies retain their own terms.
