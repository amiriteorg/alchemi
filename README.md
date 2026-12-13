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

## Use with a coding agent

Build the optional stdio MCP server with Node 22 or later, npm, and the Rust prerequisites above.

```sh
npm ci --prefix packages/alchemi-mcp --ignore-scripts
make build-mcp
```

For clients that use `mcpServers`, add this entry to the client configuration. Replace both example paths with absolute paths. The first points into this Alchemi installation. The second selects a trusted Git checkout with at least one commit.

```json
{
  "mcpServers": {
    "alchemi": {
      "command": "node",
      "args": [
        "/absolute/path/to/alchemi/packages/alchemi-mcp/dist/server.js",
        "--root",
        "/absolute/path/to/your/project"
      ]
    }
  }
}
```

The client starts the process. It communicates over stdin and stdout. There is no port or background service to manage. The server finds the release binary in this checkout by default. To use a different installation, append `--binary` and the absolute path to the matching Alchemi executable.

| Tool | Arguments | Result |
| --- | --- | --- |
| `alchemi_check_diff` | Optional `paths` array of exact relative file names and optional `depth` of `"fast"` | Number of changed web files scanned and their built-in findings |
| `alchemi_explain_finding` | `findingId` from the last check | Evidence, impact and guidance for that finding |
| `alchemi_verify_patch` | `findingId` and `unifiedDiff` for the same file | Static comparison by default, plus optional isolated npm checks |

Try asking your agent to **check my changes, explain the first finding, and preview a fix without editing files**. A scan includes staged, unstaged and untracked sources against HEAD. Omitting `paths` or passing an empty array selects all matching changes. Specify up to 100 file paths to narrow a large scan. More than 200 findings returns an error. Start a new check after edits or a server restart.

**Patch checks default to static previews.** Use a single unified diff of at most 64 KiB with `--- a/path` and `+++ b/path` headers, LF line separators and exact context. The server rejects stale source, policy changes and mismatched patches. It never writes the edit. A clean static preview still returns `verified: false`, with build and test results set to `null`. It cannot establish that the project builds or that the change is safe to apply.

Only use the server with a trusted Git configuration. Your MCP client receives file paths, symbols and findings. Review its data-sharing settings. See [the server design](docs/decisions/0003-stdio-mcp.md) for limits and trust boundaries.

### Optional build and test verification

For a small npm project, you can have `alchemi_verify_patch` test a proposed edit in disposable Docker containers. The server never applies the edit to the checkout. Enable this only for a trusted checkout, Docker installation and image. Project scripts run inside the containers and can read the included source files.

The project needs a root `package.json` with `build` and `test` scripts. If a `typecheck` script exists it must pass too. Each script starts from the same proposed source in a fresh container. Each must finish in six seconds without downloading packages or relying on artifacts from the previous stage. Use an image with Node, npm and your required offline dependencies already available.

To try the dependency-free integration suite with a running local Docker engine, run these commands from the Alchemi checkout after building the MCP server.

```sh
docker pull node:24-alpine
export ALCHEMI_SANDBOX_IMAGE="$(docker image inspect --format '{{.Id}}' node:24-alpine)"
export ALCHEMI_DOCKER_SOCKET="$HOME/.docker/run/docker.sock"  # Docker Desktop on macOS
make check-sandbox
```

On Linux the socket is often `/var/run/docker.sock`. Use the actual path for your local engine. The environment variables above configure the test suite only. To enable the server, append both pairs below to the MCP client's `args` array, replacing the example values with the full image ID and absolute socket path.

```json
[
  "--sandbox-image", "sha256:<64 lowercase hexadecimal characters>",
  "--docker-socket", "/absolute/path/to/docker.sock"
]
```

The runner accepts one non-test source file under `src/`. It copies non-hidden JS, TS, JSX and TSX sources, the root manifest and optional root `tsconfig.json` into a snapshot capped at 1,000 files and 8 MiB. There are no checkout mounts, image pulls at verification time, or network downloads. The source and test scripts must fit this layout.

- A static regression stops the run before Docker starts.
- A `docker-npm` result includes the image, snapshot, diff and run IDs, duration, and individual stage outcomes. A `null` stage did not run. Only passing required stages and a successful re-scan can yield `verified: true`.
- A failed script returns `verified: false`. Missing Docker, timeouts, missing required scripts and changing inputs produce a tool error. There is no host execution fallback.

Verification covers this snapshot and the configured tests. It cannot establish that the tests cover every behavior. [Read the isolation and trust assumptions](docs/decisions/0004-npm-sandbox.md) before enabling it.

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
make check-mcp          # build and exercise the server with an SDK client
```

See the [architecture decision](docs/decisions/0001-local-scan.md) and [fixture tests](crates/alchemi-cli/tests/scan.rs). The [external diagnostics decision](docs/decisions/0002-external-diagnostics.md) describes the trust boundaries. Browser-based UX checks are planned.

## License

Alchemi is available under either the [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE) license, at your option. Third-party tooling and dependencies retain their own terms.
