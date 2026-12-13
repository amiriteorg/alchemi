<img src="assets/icon.svg" width="56" height="56" alt="">

# Alchemi

Alchemi checks local code changes and returns findings that a developer, coding agent, or CI job can act on. Each finding includes a file, line range, evidence, impact, and stable ID.

The first release in development checks JavaScript, TypeScript, JSX, and TSX. It parses files locally with Tree-sitter. Scans require no API key, model, or project dependency installation.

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

JSON is the default. It contains an array sorted by relative path and source position. SARIF carries the same IDs in `partialFingerprints["alchemi/v1"]`. IDs hash the rule, relative path, enclosing symbol when available, syntax tokens and duplicate occurrence. Blank lines and comments above a match leave its ID unchanged. Moving a file or changing matched tokens can change it.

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

## Scan boundaries

- `--diff REV` runs at the Git root. It checks whole files changed against a commit, including staged, unstaged, and non-ignored untracked files. Deleted files are excluded. Existing findings elsewhere in a changed file can appear.
- The scanner respects local ignore files, skips symbolic links, and excludes `.git`, `node_modules`, `target`, `dist`, and `coverage`. Supported extensions are `.js`, `.mjs`, `.cjs`, `.jsx`, `.ts`, `.mts`, `.cts`, and `.tsx`.
- Supported files and configuration must be UTF-8 and at most 2 MiB each. Unreadable files and unsupported syntax stop the scan. Use Git diff mode only in checkouts whose Git configuration you trust.
- Reports can contain paths and symbol names. Review them before sharing. Alchemi does not modify the scanned files or generate patches.

## Development

```sh
make check   # formatting, Clippy, unit and end-to-end tests
make build   # optimized binary
```

See the [architecture decision](docs/decisions/0001-local-scan.md) and [fixture tests](crates/alchemi-cli/tests/scan.rs). The next milestones cover external analyzer adapters, native type checks, and an MCP interface. Sandbox patch verification and browser-based UX checks are planned. The security checks used to develop this repository run separately from the Alchemi CLI.

## License

Alchemi is available under either the [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE) license, at your option. Third-party tooling and dependencies retain their own terms.
