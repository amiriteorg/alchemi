# 0042. Explicit offline analyzer stages

Accepted for local CLI use. This supersedes the offline-import-only part of
[ADR 0002](0002-external-diagnostics.md) for three tools. Its compiler and
import contracts continue to apply.

## Decision and scope

Users of `scan` and `audit` can select Semgrep, Gitleaks and OSV-Scanner
individually with repeated `--run-analyzer` arguments. They supply an immutable
`--analyzer-image` ID and an absolute local `--analyzer-socket`. The two options
are separate from the Node, Python and browser runtime settings. No option
is available to repository configuration, MCP requests or runtime scripts.

A CLI-owned file walk supplies the input snapshot. Each tool sees its own
subset in a fresh container. Snapshot paths must be relative and regular
files must meet the existing 2 MiB limit. The union is limited to 4,096
files and 16 MiB including paths. Encoding bytes as hex inside JSON keeps
binary inputs lossless and avoids unpacking repository archives. The CLI
checks file names and content digests again before printing, including
when a tool had zero findings. Keep the checkout stable during a run.
These comparisons cannot detect changes reverted between reads.

* Gitleaks reads current files with a fixed policy in the image. Override
  project config, ignore lists and inline allow comments. The tool still
  applies its own rules, file type and binary handling.
* Semgrep runs the OSS engine against local image rules with metrics and
  version checks off. Exclude project ignore/config files for Semgrep,
  disable inline suppression and require a nonempty scanned path list.
  A completed run covers the targets the selected rules actually matched
  for analysis. Unsupported languages can be skipped.
* OSV-Scanner receives explicit lockfile paths and uses a local cache in the
  image. Select `package-lock.json`, `yarn.lock`, `pnpm-lock.yaml`, `Cargo.lock`,
  `requirements.txt`, `go.mod`, `Gemfile.lock`, `composer.lock`, `poetry.lock`,
  `Pipfile.lock` and `uv.lock`. Require nonempty package results for every
  selected path. An unsupported format or a dependency-free file may
  therefore return incomplete. An offline cache can be stale or incomplete.
  The operator owns its contents, freshness and licensing.

All tools see the usual inventory exclusions, including repository ignore
rules. Check these rules before treating a scan as comprehensive. Diff scans
filter findings after analysis. Audit keeps its full scope. Scanners cannot
establish that a behavior meets a requirement or authorize a patch.

## Trust boundaries and failures

Trust the Alchemi installation, local Docker client, engine, image, policies
and cache. Build images from operator-controlled inputs on a local Docker
context. The optional builder fetches the base by digest and checks the
release archive and binary SHA-256 values before use. It copies only selected
files into a temporary build context. It never uses the candidate checkout
as a Docker context. Do not put credentials in the rules or image.

The [existing isolation boundary](0004-npm-sandbox.md) applies, including no
network, host mounts or image pulls. The embedded Python entry point runs
in isolated mode. Scanner commands are fixed argument vectors with no shell.
Project data and raw diagnostics are sensitive even in local temporary
storage. The scanner has 50 seconds inside a 60-second stage, one CPU and
512 MiB. Large databases or repositories may exceed those limits. The host
accepts at most 2 MiB per report. Other stage limits remain unchanged.

Check exit status as well as output. OSV can emit package JSON even without
a usable cache. Treat scanner errors, missing inputs, inconsistent statuses,
invalid paths and stale snapshots as incomplete and withhold the report.
No host fallback. Existing adapters discard messages, source snippets and
matched secret values. Paths, rule IDs and dependency metadata still appear.
External results cannot be exported with built-in source hash attestations.

## Dependencies and compatibility

No new Rust or npm dependency. The optional image provides the real tools
needed to produce each existing diagnostic format. Upstream license checks
covered [Semgrep CE 1.185.0](https://github.com/semgrep/semgrep/blob/v1.185.0/LICENSE)
(LGPL 2.1), [Gitleaks 8.30.1](https://github.com/gitleaks/gitleaks/blob/v8.30.1/LICENSE)
(MIT) and [OSV-Scanner 2.7.1](https://github.com/google/osv-scanner/blob/v2.7.1/LICENSE)
(Apache 2.0). This is a local recipe. Redistribution of an image, bundled
components or third-party rules requires its own license review.

The CLI flags are additive. A report and a live run for the same tool
conflict, as do repeated tools. JSON, SARIF, audit and exit code contracts
stay unchanged. The report alone cannot distinguish imports from live runs.
Record the invocation, image ID and cache date alongside the report.
Omit all three new flags to revert to the prior path.

## Verification

Run from the trusted Alchemi checkout with a local engine. The fixture
image contains a synthetic marker rule and a one-advisory npm cache.
Use it only for these tests.

```sh
export ALCHEMI_DOCKER_SOCKET="$HOME/.docker/run/docker.sock"
ALCHEMI_ANALYZER_IMAGE=$(python3 tools/analyzers/build.py --fixture)
export ALCHEMI_ANALYZER_IMAGE
make check-analyzers
cargo test --locked -p alchemi-cli --test scan --test imports --test audit
```

The [live tests](../../crates/alchemi-cli/tests/analyzers.rs) compare complete
scan and audit results to offline imports and cover a missing ecosystem,
no matching targets, clean inputs, conflicting selections and ignored
scanner configuration. Also run `make check-sandbox check-audit check-browser
check-mcp` with the runtime images described in the README and run the
full Invincible profile.
