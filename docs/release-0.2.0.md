# 0.2.0 · Release decision packet

**Hold publication.** This packet lists what 0.2.0 adds to the decisions of the
[0.1.0 packet](release-0.1.0.md). Merging it authorizes neither a tag nor
distribution. Read the [release notes](0.2.0.md) alongside the
[build procedure](release.md).

Responsibility, privacy, retention, distribution, withdrawal and the form of the
final decision stay as they are there.

## What needs the owner's approval

| New since 0.1.0 | What it changes |
| --- | --- |
| A third package, static for x86-64 Linux | [Images of machines](decisions/0250-machine-images.md) get the program from it. It has its own build, package list, statement and signature. |
| The signing workflow takes the target `static` | It signs statements for one more package. Its rights, its environment and the approval in front of it are the same. |
| The validator takes statements for 0.2.0 only | Nobody can sign another package as 0.1.0. |
| Checks can run [inside the machine around them](decisions/0249-enclosing-vm.md) | Project code can run in a new place, without a container. It needs an option of the operator and a statement by root in that machine. |
| [`alchemi serve`](decisions/0236-base-server.md) stays open on a local socket | It keeps commits in memory for one user. No run needs it, and each decides by itself without it. |

The program has the same 97 packages from crates.io as 0.1.0, with the same
versions, checksums and licenses. The Rust toolchain is the same too. The GitHub
App, the MCP server, the Action and the tools for workflows are in no package.

## What is not shown

- **No run on Kata with Cloud Hypervisor.** The checks inside a machine ran in
  containers, in Apple's virtual machines and in an emulated x86-64 machine.
- **Known misses and false alarms** are in the [Arena](arena.md). They are the
  same as before the version changed.
- **Rust files take longer.** The small Rust corpus needs 286 µs instead of 212,
  because each file is also read for seven more rules.
- **One maintainer.** No second person reviewed this version.

Accept each of them in the final decision, or hold the release.

## Steps

1. Read the changes to [the workflow](../.github/workflows/release-sign.yml) and
   [the validator](../tools/release_statement.py). Then merge.
2. On that commit of `main`, start [the rehearsal](release.md#linux-rehearsal)
   and [a test signature](release.md#sign-and-verify-a-statement).
3. Build the packages on trusted hosts: one on a Mac, with Developer ID and
   Apple's notarization, and two on a native x86-64 host with Ubuntu 24.04.
4. Sign one statement for each package. Verify all of them in another place.
5. Record the decision as the [0.1.0 packet](release-0.1.0.md#owner-decision)
   says, with the full commit and the SHA-256 of the final manifest. Then tag
   `v0.2.0` and publish.
6. Afterwards update the [Homebrew formula](https://github.com/amiriteorg/homebrew-tap),
   the website under `site/`, the date in the [changelog](../CHANGELOG.md) and
   the status in the [release notes](0.2.0.md).
