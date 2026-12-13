# 0043. SwiftLint findings and SwiftPM advisory binding

Accepted for opt-in CLI use. Extends [0042](0042-local-analyzers.md).

## Decision

`scan` and `audit` accept `--swiftlint-report` with the
[SwiftLint JSON reporter](https://github.com/realm/SwiftLint/blob/0.65.1/Source/SwiftLintFramework/Reporters/JSONReporter.swift)
shape. Validate each path against the local inventory. Check one-based
lines and bound optional columns by the line's UTF-8 length plus one.
An omitted character is acceptable. A missing file or line is incomplete.
Only retain rule identifiers, severity and line locations. Discard type
and reason strings. Preserve the existing fingerprint and SARIF algorithms.

The optional `swiftlint` stage uses the existing local Docker boundary.
It receives only regular `.swift` files, with no repository rules or
build scripts. Pass every file explicitly, disable SourceKit and caching,
and select three rules for forced casts, forced tries and forced unwraps.
Require a JSON array, no stderr and exit 2 for error violations or 0
otherwise. The host still returns the normal scan or audit exit code.
A literal inline enable or disable directive, even in a string, stops
this stage because it could change coverage. A successful lint run
cannot prove that a project parses, builds or behaves correctly.

## Dependency evidence

The existing OSV adapter now checks `Package.resolved` records against the
referenced local file before emitting a report. A SwiftURL package requires
a SwiftPM lockfile. Only schema versions 2 and 3 with versioned HTTPS
remote source pins are supported. Match the repository path with the
scheme and trailing `.git` removed and compare the version exactly.
GitHub paths compare without ASCII case distinctions. Other hosts
require exact spelling. Do not fetch a URL or run a package manager.

Offline reports can omit unaffected packages. Require a nonempty,
unique subset for each reported Swift lockfile and validate records
without advisories too. A report without any source entries makes no
coverage claim. A live run requires the full pin set. Recheck the
snapshot digests even when an input has no findings. A matching version
cannot authenticate a Git revision, producer, database or report date.

OSV-Scanner 2.7.1 matched the synthetic advisory for a lowercase GitHub
path but missed the same dependency when the owner and project used mixed
case. The runner reads the operator's offline SwiftURL archive and aligns
the URL spelling in its disposable copy when a unique GitHub spelling
exists. Conflicting spellings fail the run. The adapter compares the
result to the original pins. Live OSV rejects a visible `Podfile.lock`,
including alongside a SwiftPM file, because this scanner version could
not extract CocoaPods dependencies.

## Toolchain and rollback

The Swift image is separate from the Semgrep and Gitleaks image. It uses
[SwiftLint 0.65.1](https://github.com/realm/SwiftLint/blob/0.65.1/LICENSE)
(MIT) and the [CPython 3.13](https://github.com/python/cpython/blob/3.13/LICENSE)
runtime (PSF license and bundled notices) for the existing stdin protocol.
The multi-architecture base images are pinned by digest. OSV uses the
same verified binary and cache layout as the original scanner image.
No Rust or npm dependency is added. Only local image builds are intended.
The CLI never selects an image from project data.

Existing web flags keep their defaults. Swift reports that cannot be bound
to local inputs now exit 2. Regenerate stale exports and use a supported
lockfile or omit the Swift-related inputs. A Swift report cannot authorize
a patch or source hash export. Neither an SDK nor a simulator is used.

## Verification

Run the offline contract tests and the live fixture on a trusted local
Docker engine. Use the generated fixture image only for tests.

```sh
cargo test --locked -p alchemi-cli --test swift --test scan --test imports --test audit
export ALCHEMI_DOCKER_SOCKET="$HOME/.docker/run/docker.sock"
ALCHEMI_SWIFT_IMAGE=$(python3 tools/analyzers/build.py --swift --fixture)
export ALCHEMI_SWIFT_IMAGE
make check-swift
```

The [fixture](../../fixtures/swift-sample) pairs three unsafe operations
with safe alternatives and comment and string controls. The tests compare
the live scan and audit to their imported equivalents, reject stale or
ambiguous records, verify a mixed-case package lookup and check that the
original file remains unchanged. Repeat the generic analyzer, sandbox,
audit, MCP and browser suites with their respective images.
