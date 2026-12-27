# CLI release plan

See the [0.2.0 owner packet](release-0.2.0.md) and [CLI notes](0.2.0.md), and the
[0.1.0 packet](release-0.1.0.md) for the decisions that still apply. The workspace
version in [Cargo.toml](../Cargo.toml) is a development version until it is on
[GitHub Releases](https://github.com/amiriteorg/alchemi/releases). A successful PR
job produces no public download.

## Candidate matrix

| Platform | Intended check | Distribution status |
| --- | --- | --- |
| Linux x86-64 on Ubuntu 24.04 | Hosted Rust and package checks | Candidate only |
| macOS on Apple silicon | Native Rust and package checks on a trusted Mac | Candidate only |
| Linux x86-64 and ARM64 in [images of machines](enclosing-vm.md#build-the-image) | Static program, package checks and `make check-enclosure` with a template | Candidate only |
| Other architectures and operating systems | No release gate defined | Unverified |

This matrix describes the CLI host. It does not imply support for analyzing
native Apple projects or running iOS simulators. The stdio MCP adapter, GitHub
adapter, optional compilers and Docker images have separate installation and
trust requirements. They are outside the CLI archive.

## Before cutting a candidate

1. A human must approve the [threat model](decisions/0040-ci-and-trust-boundaries.md),
   assign source and evidence owners, designate release approvers and name a
   security contact. Record support, retention and rollback responsibilities.
2. Agree on the distribution channel, public signing identity, verification
   policy and revocation path. The proposal is GitHub Releases with versioned
   archives, SHA-256 checksums, signed provenance and a dependency SBOM for
   each target. None of these publication permissions belong to PR jobs.
3. Choose a reviewed commit on main. Match the workspace version, lockfile,
   [changelog](../CHANGELOG.md) and release notes. Document report and CLI
   compatibility, required adapters and migration or rollback steps. Verify
   the actual PR checks and review dependency and license changes.
4. Refresh the [Arena reference measurements](arena.md) for the release
   using [ADR 0211](decisions/0211-independent-arena.md). Review misses,
   control outcomes, corpus IDs and timing changes before selecting the
   final revision. Keep the upstream MIT notice with the Jest examples.

## Rehearse locally

Use a fresh trusted native clone, the pinned Rust toolchain, Git, Make, a C
compiler and Python 3.9 or later. Run the full profile and the affected
integration suites listed in [AGENTS.md](../AGENTS.md). For example, on an
unchanged checkout, the following commands retain a local unsigned candidate
in a new directory. The default `make check-package` discards its temporary
archive.

```sh
./.agents/bin/eng verify --profile full --ci
./.agents/bin/eng evidence verify
python3 tools/package_cli.py --output target/candidate
(cd target/candidate && shasum -a 256 -c SHA256SUMS)
```

[The rehearsal](../tools/package_cli.py) builds the native locked workspace,
checks the Cargo executable path and packages the CLI with both license files.
It compares every extracted byte against its input and runs the unpacked CLI
in a temporary directory. Version, clean scan, intentional finding and invalid
syntax must produce their documented results. The output directory must be
new. Archive metadata is normalized. Different toolchains and hosts can still
produce different binaries.

Record the exact revision, host, toolchain, image IDs, test results and
artifact digest together. Recheck that the checkout stayed clean. Use
`eng release-check` with the actual candidate, reviewed notes and rollback
plan. For example, for the current development version, from a shell with
exactly one archive in the candidate directory:

```sh
./.agents/bin/eng release-check --version 0.2.0 \
  --artifact target/candidate/*.tar.gz --notes CHANGELOG.md --rollback docs/release.md
```

A local check can pass without authenticating a signature. Before publishing,
require the SBOM, signature and provenance for the final bytes, validate them
independently against the approved identity, and record any skipped checks.
Unsigned checksums only detect mismatches against a trusted reference.

## Promotion and recovery

- Build the approved source in a separate trusted environment. Never promote
  a PR runner's output. Make any required platform signing and notarization
  part of the final build before computing release hashes. Rehearse the final
  signed package. Bind provenance to those same bytes and the reviewed source.
- Obtain explicit human authorization for the exact revision and digests before
  tagging or publishing. Verify the downloaded bytes, signer, source revision,
  SBOM and CLI smoke tests again on each supported target. Stop on any mismatch.
- Keep the previous verified package and matching adapters. For a bad release,
  pause rollout and notify owners. Preserve evidence and withdraw affected
  downloads through the authorized channel. Verify the previous package's
  identity and digest, restore it in a separate directory, switch the local
  launcher and restart MCP clients. Recheck version, scans and a representative
  audit. On first release, fall back to the last reviewed source build.
- The CLI package installs no database, service or project migration. Retain
  user configurations and audit contracts separately. A rollback must not
  rewrite repositories or erase evidence. Rotate compromised credentials
  through the responsible owner. Publish a corrected version only after a new
  approval and verification cycle.

## Linux rehearsal

Run [CLI release rehearsal](../.github/workflows/rehearsal.yml) manually
on the selected ref and check the printed SHA against the reviewed commit.
The job uses Ubuntu 24.04 x86-64, runs the full engineering profile,
checks evidence freshness and smoke-tests a new unsigned archive. It
prints the archive digest and discards the files with the runner. The
workflow also tests changes to its own definition on pull requests.
A PR run checks GitHub's proposed merge commit and cannot substitute for
a run on the chosen main revision. No job in this workflow signs, uploads
or promotes an archive. An SBOM and independently verified signatures
are still required on the final trusted builds.

## Rehearse a Rust dependency SBOM

Use a fresh trusted checkout on the native target. Run the full profile
above first. The optional build uses three external tools under MIT OR
Apache-2.0. Cargo Auditable embeds the resolved Rust packages in the CLI.
Rust Audit Info reads them back and auditable2cdx converts them to CycloneDX.
Install the pinned tools in a separate tool directory on your PATH.

```sh
cargo install --locked --version '=0.7.8' cargo-auditable
cargo install --locked --version '=0.5.4' rust-audit-info
cargo install --locked --version '=0.1.2' auditable2cdx
python3 -IB tools/test_package_cli.py
python3 -IB tools/package_cli.py --auditable --output target/auditable
(cd target/auditable && shasum -a 256 -c SHA256SUMS)
./.agents/bin/eng release-check --version 0.2.0 \
  --artifact target/auditable/*.tar.gz --artifact target/auditable/*.cdx.json \
  --require-sbom --sbom target/auditable/*.cdx.json \
  --notes CHANGELOG.md --rollback docs/release.md \
  --attest target/auditable/unsigned.intoto.json
./.agents/bin/eng evidence verify
```

This build uses a separate Cargo target directory. The packager reads the
CLI back from the archive and checks the application, package versions
and dependency edges before writing either output. Keep this archive
together with its own SBOM, checksums and unsigned statement. The ordinary
archive has different bytes. Do not attach this SBOM to it.

The inventory covers the Rust packages recorded in the executable. Review
native libraries, toolchain inputs, notices and licensing separately.
Both the local and hosted rehearsals leave signing and publication to the
trusted release process. Repeat verification on the final bytes after any
platform signing step.

## Build the static program for images

[Images of virtual machines](enclosing-vm.md#build-the-image) need a program that
starts without the host's libraries. Build it on Linux with the processor that
the machines have. It needs the tools from above, musl's compiler and its Rust
target:

```sh
sudo apt-get install musl-tools
rustup target add "$(uname -m)-unknown-linux-musl"
python3 -IB tools/package_cli.py --static --auditable --output target/static
(cd target/static && sha256sum --check SHA256SUMS)
sha256sum target/static/SHA256SUMS
```

The last digest is what `--sums` expects. The packager refuses a program that
names an interpreter or a library. This package list also names the digest of
the program, since nobody signs that file itself later. The hosted rehearsal
builds the same on Ubuntu 24.04 x86-64, puts it into an image, starts that
without a network and requires a changed one to fail.

## Sign and verify a statement

Use [ADR 0215](decisions/0215-release-signing.md) and the [owner packet](release-0.2.0.md).
Dispatch only from reviewed main with its **full** commit ID. The default
exercise creates a public test statement. No binaries are submitted.

```sh
gh workflow run release-sign.yml --repo amiriteorg/alchemi --ref main \
  -f revision="$REVIEWED_COMMIT" -f target=rehearsal
```

For a release, first verify all retained bytes on trusted hosts. Use
`eng release-check --attest` with relative artifact paths under
`target/linux/`, `target/static/` or `target/mac/`. Pass the final tarball, CycloneDX file,
then the stapled Mac disk image when applicable, in that order. Use
`--require-sbom`. `eng` names a release record by the second, and two checks
in the same second overwrite each other. So check one package at a time, with
`sleep 1` in between, and verify the evidence chain after the last one.
Confirm the statement contains only public metadata and independently record
its SHA-256.
Dispatch with target `linux`, `static` or `mac`, the exact digest in `digest` and
the statement file's single-line base64 in `statement`. Never enter
private evidence, credentials or binaries. Review the workflow source,
commit and inputs before approving the environment prompt.

Download the two files into a new directory within seven days. Use
[Cosign](https://docs.sigstore.dev/cosign/verifying/verify/) 3.1.6 in a
separate trusted environment. Set `RUN_ID` to the approved run.

```sh
gh run download "$RUN_ID" --repo amiriteorg/alchemi --name signed-statement
cosign verify-blob --bundle statement.sigstore.json \
  --certificate-identity https://github.com/amiriteorg/alchemi/.github/workflows/release-sign.yml@refs/heads/main \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  --certificate-github-workflow-repository amiriteorg/alchemi \
  --certificate-github-workflow-ref refs/heads/main \
  --certificate-github-workflow-trigger workflow_dispatch \
  --certificate-github-workflow-sha "$REVIEWED_COMMIT" statement.json
```

Reject a changed statement and an unexpected signing identity. Rehearsals
have the `REHEARSAL.txt` subject and a test predicate. Never publish them
as release provenance. For each actual package compare the statement
byte-for-byte with the approved copy. Rehash every named subject, verify
the source, builder and scope, and retain the bundle with the manifest.
Obtain final approval before tagging.
