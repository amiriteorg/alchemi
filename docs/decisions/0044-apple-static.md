# 0044. Parse Swift syntax and Apple metadata in the Swift image

Accepted for opt-in local scans and audits. Extends [0043](0043-swift-reports.md).

## Decision

Use `--run-analyzer apple` to send only visible `.swift` files, files named
`Info.plist`, `.entitlements` and `.xcprivacy` files to the existing isolated
Docker runner. The operator selects an immutable local image and socket.
Only the image build compiles code, using Alchemi's own Swift visitor.
No candidate build, package resolution, macro expansion, signing, SDK or
simulator is involved. Omit the flag to revert to the previous behavior.

The image uses SwiftParser and SwiftSyntax from the digest-pinned Swift
6.3.2 toolchain to distinguish executable syntax from comments and strings.
The [Swift](https://github.com/swiftlang/swift/blob/swift-6.3.2-RELEASE/LICENSE.txt)
and [SwiftSyntax](https://github.com/swiftlang/swift-syntax/blob/603.0.0/LICENSE.txt)
licenses use Apache 2.0 with the Swift runtime library exception. Keep
the existing Python runtime for standard library XML and binary plist
decoding. There is no new Rust or npm dependency. Builds are local only.

## Rules and limits

The host assigns all messages, categories and severities. Each rule ID
starts with `alchemi.apple.`.

| Suffix | Evidence required |
| --- | --- |
| `empty-catch` | Catch body has no statements |
| `legacy-tls` | Direct assignment of TLS 1.0 or 1.1 to the minimum version on a local default or ephemeral URLSessionConfiguration |
| `sensitive-default` | Direct `UserDefaults.standard.set` with a recognized credential-like literal key, excluding nil and Boolean literals |
| `arbitrary-loads` | Broad [transport exception](https://developer.apple.com/documentation/bundleresources/information-property-list/nsapptransportsecurity/nsallowsarbitraryloads) without a granular override key |
| `camera-description` | Blank [usage description](https://developer.apple.com/documentation/bundleresources/information-property-list/nscamerausagedescription) or a direct sibling video access request and no description in an APPL plist |
| `library-validation` | The [disable library validation entitlement](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.cs.disable-library-validation) is true |
| `tracking-domains` | [Tracking](https://developer.apple.com/documentation/bundleresources/privacy-manifest-files) enabled without a nonempty domain |
| `collection-details` | A [collected data entry](https://developer.apple.com/documentation/bundleresources/describing-data-use-in-privacy-manifests) lacks a type, purpose, linkage flag or tracking flag |
| `missing-reasons` | A [declared API category](https://developer.apple.com/documentation/bundleresources/describing-use-of-required-reason-api) has no nonempty reason |
| `defaults-declaration` | A sibling writes to [standard defaults](https://developer.apple.com/documentation/foundation/userdefaults) and the existing manifest omits that API category |

Sibling means the same directory. Files can belong to different targets.
The analyzer cannot infer a missing file, inspect generated build settings,
resolve aliases, type-check symbols, validate reason codes or establish
whether data is sensitive. Review the built target separately. Static
findings cannot establish runtime behavior or authorize repairs.

## Failure and evidence

Require one result for every selected path, including clean files. Reject
unknown fields, unknown rules, file type mismatches and invalid line numbers.
Use physical Swift lines and line 1 for whole metadata files. Return only
paths, rule signals and lines from the worker. Values, keys from candidate
code, parser diagnostics and raw source stay out of the findings.

An empty input set, Swift parse error, metadata decoding error, duplicate
dictionary key, invalid XML nesting, entity declaration or incomplete worker
response stops the scan with exit 2. The XML structure check precedes
plistlib because the decoder alone can silently take the last of two root
dictionaries. Only fields used by the rules receive semantic checks.

## Verification

With a local Docker socket set in `ALCHEMI_DOCKER_SOCKET`, build a test-only
image and run the paired [fixtures](../../fixtures/apple).

```sh
cargo test --locked -p alchemi-cli --test apple --test swift --test scan --test imports --test audit
ALCHEMI_SWIFT_IMAGE=$(python3 tools/analyzers/build.py --swift --fixture)
export ALCHEMI_SWIFT_IMAGE
make check-apple check-swift
```

The Python build stage runs three offline unit tests for granular transport
overrides, camera target inference and independent API categories. Only the
tested helper is copied into the runtime image.

Check eight exact seeded findings, zero on safe controls, additional
defaults and collection cases, binary plists, malformed inputs, stable
IDs, JSON and SARIF output, audit integration and unchanged source.
Use the separate images for analyzer, sandbox, audit, MCP and browser
regressions. A clean fixture is evidence only for those cases.
