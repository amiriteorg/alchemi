# 0.1.0 · Release decision packet

**Hold publication.** This packet records decisions for the standalone CLI.
Merging it authorizes neither a tag nor distribution. Read the
[release notes](0.1.0.md) alongside the [build procedure](release.md).

## Responsibility

| Decision | Owner and scope |
| --- | --- |
| Source, rules and releases | Amiriteorg owns the project. [@wckdboy](https://github.com/wckdboy) reviews changes, approves the final manifest and can withdraw a release. |
| Evidence | @wckdboy holds the project's private build records and handles access and deletion requests. Operators control evidence for their installations. |
| Security | @wckdboy receives [private vulnerability reports](../SECURITY.md). Private reporting was enabled and the public form link checked on 17 December 2026. Message delivery has not been tested. |
| Support | Target the latest stable CLI for fixes. No older branch or service availability guarantee. |

There is one human maintainer. A second clean verification pass checks for
errors but provides no independent human review. If the owner is unavailable,
hold publication. Record acceptance of this risk in the final decision.

## Boundaries and privacy

The owner approved the [ADR 0040 threat model](decisions/0040-ci-and-trust-boundaries.md)
for this release plan. Review any new execution, network or signing boundary
before using it.

- Treat source, tests, reports and PR builds as untrusted. Static review can
  miss omitted files and custom conventions. A passing test can miss a wrong
  answer. Keep independent examples and distinguish incomplete evidence.
- Runtime checks require explicit configuration. The operator trusts the
  local kernel, engine and reviewed image. Use disposable isolated guests
  without secrets, host mounts or external network access. Never promote
  a PR binary or expose signing permissions to a PR.
- Built-in local review needs no upload. Paths, commit IDs, diagnostics,
  hashes, code in patches and tool replies can still identify a project.
  Operators choose recipients, retention and deletion for local data.
  CI logs, agent clients, opt-in telemetry, model providers and forge exports
  have separate policies. Inspect and minimize data before enabling them.
- For project-managed copies, keep private PR diagnostics for seven days
  and restricted rehearsal records for 90 days. Keep public attestations
  available for the release lifetime. Preserve incident holds. These are
  owner procedures. The CLI does not enforce deletion or set provider retention.

## Distribution and verification

1. Use versioned [GitHub Releases](https://github.com/amiriteorg/alchemi/releases)
   under `v0.1.0`. Target Ubuntu 24.04 x86-64 and macOS on Apple silicon.
   Other targets have no defined release gate. Ship the CLI and licenses.
   The Action, MCP adapter and runner images install separately.
2. Freeze a clean, reviewed main SHA. Rebuild on trusted hosts using locked
   inputs. Check the [Arena results](arena.md), licenses and native libraries.
   Use the auditable build for each target. Extract the final CLI and match
   its Rust dependency graph to that target's CycloneDX SBOM.
3. On the Mac, verify the approved Developer ID Application identity and
   team against the owner's separate record. Require hardened runtime and
   timestamp, Apple acceptance for the submitted disk image, ticket stapling,
   Gatekeeper assessment and verification of the mounted CLI and licenses.
   Compute final SHA-256 digests after stapling. Include the disk image in
   provenance. On Linux verify the retained bytes on a native x86-64 host.
4. Sign the per-target in-toto statements using Sigstore. The [signer](decisions/0215-release-signing.md)
   uses a manually dispatched, protected workflow on reviewed main,
   before tagging. Require the exact certificate identity
   `https://github.com/amiriteorg/alchemi/.github/workflows/release-sign.yml@refs/heads/main`
   and issuer `https://token.actions.githubusercontent.com`. Reject any
   other workflow, source repository or commit. Require a successful rehearsal
   before signing any release. No PR job may request this identity.
5. In a separate clean workspace verify the bundle, transparency evidence,
   source, builder, exact subjects, SHA-256 manifest, SBOM and CLI smoke
   checks. Require rejection of a deliberately changed subject. Recheck
   downloaded artifacts after publication. Retain the verification record.

## Rehearsal record

On 17 December 2026 both hosts rehearsed
[5774449958e13efef82a54ebc5cc7f0469d0cbd3](https://github.com/amiriteorg/alchemi/commit/5774449958e13efef82a54ebc5cc7f0469d0cbd3)
with Rust 1.99.1. Both passed the full CI profile, evidence verification,
the standard package, SHA-256 checks and `eng release-check --version 0.1.0`.
Both repeated the release check for a separate Cargo Auditable build with
a required CycloneDX SBOM and generated unsigned in-toto provenance.

| Host | Evidence |
| --- | --- |
| [Ubuntu 24.04 x86-64](https://github.com/amiriteorg/alchemi/actions/runs/49959070522) | 96 Rust packages including the CLI. Runner output discarded. |
| Mac mini, macOS 27.2.1 arm64 | 95 Rust packages including the CLI. Full record `20261217T022554Z-57744499` with 464 Rust tests passed and 202 ignored. All four configured scanners passed. |

These SHA-256 values identify **unsigned rehearsal bytes only**.

| Output | SHA-256 |
| --- | --- |
| Linux standard | `9dc5e51257134a7a8c2be301327c3d1282d2885c0d1260d23895c7ab70e40c94` |
| Linux auditable | `21966f59be3a409a81bacb37cf8d9109e133571732a2cd03b04a9fd06b4668e2` |
| Linux SBOM | `32c06e9aec411439c9d7e1322d7e89b68b186cada0205e9634aab2655e7338fb` |
| Mac standard | `e5827e12bd76b15d14b82f0cbc50278f23c8a293d4b33d8ee3b1223932e81def` |
| Mac auditable | `24e6d23d05cb30bf803573fcd18d1a9b3ab2ea1f6100347d5908cd8b87195cf6` |
| Mac SBOM | `43e9a7204a06e9b08e7827b6e3a76f2f3e406aaf512556227cdc20ac53bf7dbb` |

The Mac verifier compared both statements with the artifact and evidence
digests and rejected an altered subject. The pricing example detected two
mutations and missed the boundary. A temporary launcher switched from the
unpacked auditable CLI to the unpacked standard CLI, byte-identical to the
source build. Both reproduced the focused test finding and verified the same
shipping patch twice. [Arena](arena.md) matched the recorded labels and
repair outcomes, including the known Jest miss. Timings varied across runs.

These results apply only to the named revision. Repeat the checks at the
final SHA. The retained native Linux build, Apple acceptance and stapling,
verified Sigstore bundles, and final manifest approval remain release gates.

## Withdrawal and rollback

On mismatch, stop promotion. Restrict compromised credentials, preserve
private evidence and alert the owner. With owner authorization withdraw
affected downloads and publish an advisory identifying the version, hashes
and affected signer. Reject withdrawn artifacts even if a signature still
verifies. Never move a published tag or silently replace its assets.

For the first release, restore the last reviewed source build in a separate
directory. Switch the launcher, restart affected clients, then rerun the
version, scan and repair checks. Keep configuration, contracts and evidence
intact. Require a reviewed identity, new version and fresh approval to reissue.

## Owner decision

Record one dated decision with the full source SHA, target list and SHA-256
of the final manifest binding each archive, disk image, SBOM, checksum file,
statement and signature bundle. Include links to the native checks, Apple
receipt, Sigstore verification, rollback result and any accepted exceptions.
Explicitly authorize tagging and publication for those bytes. A new build,
changed digest or moved source requires a new decision.
